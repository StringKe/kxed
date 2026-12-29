# 参考手册

先用[能力与 Cargo 特性](CAPABILITIES.md)选编译开关。已经知道类型名时，查[术语](GLOSSARY.md)或[主包导出表](SPEC.md#公开名字与-prelude)。

| 要查什么 | 文档 |
| --- | --- |
| 做某件事时 kxed 已有什么 | [意图对照](INTENT-INDEX.md)（最常用的几十项） · [能力全景](CAPABILITY-MAP.md) |
| 接口的参数、权限与返回格式 | [Procedure](PROCEDURE.md) · [HTTP](HTTP.md) · [列表分页](PAGINATION.md) · [表单上传](UPLOADS.md) |
| 长连接和自定义协议 | [WebSocket](WEBSOCKET.md) · [TCP 与 UDP](TCP-UDP.md) |
| 启动时读取的文件、环境变量和默认值 | [配置参考](CONFIGURATION.md) |
| 加密、签名链接、Cookie 与验签 | [加密与签名](CRYPTO.md) |
| 抽奖、洗牌和可公开核验的随机 | [随机抽取](DRAW.md) |
| 错误码、HTTP 状态与重试 | [按错误码排查](ERRORS.md) · [失败分类](SPEC.md#12-有界接纳和错误语义) |
| 把错误发到告警平台 | [错误上报](ERROR-REPORTING.md) |
| 临时停止对外服务 | [维护模式](MAINTENANCE-MODE.md) |
| 在测试里启动应用、控制时间、断言任务和推送 | [集成测试](TESTING.md) |
| API 导出、执行顺序和停机 | [产品规格](SPEC.md) |
| 队列、报文和超时上限 | [容量与限制](LIMITS.md) |
| 操作者、软删除和历史记录 | [审计字段](AUDIT.md) |
| 类型名和缩写 | [术语表](GLOSSARY.md) |

## 按模块查

认证、数据库、缓存、消息投递、协议适配等官方插件的手册按[插件清单](../../crates/plugins/docs/README.md)查。下表只列插件之外的模块。

| 模块 | 入口 |
| --- | --- |
| 监听 | [独立监听](HTTP.md#独立-http-监听) |
| 后台执行 | [Task 与 Cron](../../crates/runtime/docs/TASK.md) · [任务存储](../../crates/runtime/docs/TASK-STORAGE.md) · [用 Redis 存储任务](../../crates/runtime/docs/TASK-REDIS.md) · [Event](../../crates/runtime/docs/EVENT.md) |
| 状态和推送 | [Resident](../../crates/runtime/docs/RESIDENT.md) · [Presence](../../crates/runtime/docs/PRESENCE.md) |
| 服务端页面 | [Livecell](../../crates/livecell/docs/LIVECELL.md) · [SDUI](../../crates/livecell/docs/SDUI.md) · [Fly](../../crates/livecell/docs/FLY.md) |
| 客户端与资源 | [跨端宿主](../../clients/README.md) · [Web SSR](../../crates/plugins/docs/WEB-SSR.md) · [分发](../../crates/plugins/docs/DELIVERY.md) |
| 开发工具 | [宏](../../crates/macros/README.md) · [写插件](../../crates/core/docs/PLUGIN.md) · [命令](../guide/04-commands.md#内建命令) |

[文档首页](../README.md) · [操作指南](../how-to/README.md) · [运行模型](../concepts/README.md)
