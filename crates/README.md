# 按用途找 crate

写业务应用通常只依赖 [kxed](kxed/README.md)。按需在该包开启特性，在 `App` 注册插件。写独立插件时依赖 [kxed-core](core/README.md)，自行组装宿主时再查 [kxed-runtime](runtime/README.md) 的模块开关。

| 用途 | 包 |
| --- | --- |
| 应用入口、协议和命令 | [kxed](kxed/README.md) · [系统服务](cli-ops/README.md) · [离线指标和异常日志](kxed/README.md#日志与离线指标) |
| 接收 HTTP 请求、维护长连接或调用其他系统 | [HTTP 与独立端口](../docs/reference/HTTP.md) · [WebSocket](../docs/reference/WEBSOCKET.md) · [TCP 与 UDP](../docs/reference/TCP-UDP.md) |
| 配置、上下文与插件接口 | [core](core/README.md) · [过程宏](macros/README.md) |
| 后台任务、事件、实时推送和集群 | [runtime](runtime/README.md) |
| 数据库、登录、缓存等可选能力 | [plugins](plugins/README.md) · [插件清单](plugins/docs/README.md) |
| 页面、组件与管理后台 | [livecell](livecell/README.md) · [站点元数据](web-site/README.md) |
| 生成 HTML，处理视图更新 | [view](view/README.md) · [view-core](view-core/README.md) · [view-macros](view-macros/README.md) |
| 复式记账和表格处理 | [ledger](ledger/README.md) · [spreadsheet](spreadsheet/README.md) |
| 时间格式、翻译及通用工具 | [duration](duration/README.md) · [i18n](i18n/README.md) · [utils](utils/README.md) |
| 启动真实进程做验证 | [smoke](smoke/README.md) |

## 从业务问题查接口

| 问题 | 参考 |
| --- | --- |
| 查同一函数在多个协议下的输入和授权规则 | [Procedure](../docs/reference/PROCEDURE.md) · [客户端与传输插件](plugins/docs/RPC.md) |
| 写入完成后通知其他服务，区分失败与未送达 | [事件投递](runtime/docs/EVENT.md) · [任务事务](runtime/docs/TASK-STORAGE.md#事务内接纳) · [错误和重试](../docs/reference/ERRORS.md) |
| 给内部服务单独设置上限，排查 413 或 503 | [独立 HTTP 监听](../docs/reference/HTTP.md#独立-http-监听) · [共享预算](../docs/reference/LIMITS.md) |
| 在停机时暂停后台循环，等本批工作结束 | [插件受管任务](core/docs/PLUGIN.md#9-managed-task) · [任务与定时调度](runtime/docs/TASK.md) |
| 复现 HTTP 请求、检查身份与后台结果 | [集成测试](../docs/reference/TESTING.md) · [可运行示例](../examples/README.md) |

[依赖方向](../docs/maintainers/LAYOUT.md) · [发布顺序](../docs/maintainers/RELEASING.md#打包依赖顺序)
