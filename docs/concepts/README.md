# 运行模型

假设用户提交一笔订单。接口要立即返回订单号，发邮件可以稍后完成，在线页面还要看到状态变化。三件事对失败的容忍度不同，适合分别用 Procedure、Task 和 Presence。

## 什么业务需求该选哪种能力

| 需求 | 选择 | 一次调用能保证什么 |
| --- | --- | --- |
| 客户端等业务结果 | [Procedure](../reference/PROCEDURE.md) | 查询或写操作返回结果，订阅持续返回事件 |
| 读取原始请求、文件或自定义协议帧 | [HTTP](../reference/HTTP.md) 或 [WebSocket](../reference/WEBSOCKET.md) | 接收连接的进程处理请求 |
| 进程重启后仍要继续执行 | [Task](../../crates/runtime/docs/TASK.md) | 持久队列接收任务后返回任务 ID，执行可能重试 |
| 每天定时生成账单 | [Cron](../guide/11-cron.md) | 调度器按日历触发任务 |
| 把计算交给工作进程，等结果再响应 | [dispatch](../guide/15-dispatch.md) | 调用方等待函数返回或超时 |
| 通知其他模块订单已创建 | [Event](../../crates/runtime/docs/EVENT.md) | 默认只投递到本进程，持久订阅交给任务队列 |
| 同一房间的消息必须逐条处理 | [Resident](../../crates/runtime/docs/RESIDENT.md) | 同一业务键的调用在归属进程内串行执行 |
| 推送给在线用户 | [Presence](../../crates/runtime/docs/PRESENCE.md) | 按连接位置投递，入队成功仍可能在断线时丢失 |

## 状态归属与故障恢复

订单写库成功后，进程可能在发送邮件前退出。使用支持事务的 SQL 任务存储时，可以把订单和任务放进同一事务。任务执行时用订单号去重，避免重试导致重复发信。见[任务教程](../guide/10-tasks.md)。

在线页面可能错过推送。重新连接后，先拉取订单当前状态，再继续订阅。需要补发历史消息时，查[可靠推送](../../crates/plugins/docs/RELIABLE-PUSH.md)。

房间的内存状态随进程退出而消失。新进程可以接管后续消息，需要恢复的状态由业务存储。外部写入还要校验写入方是否仍有权更新。见[接管规则](../../crates/runtime/docs/RESIDENT.md)。

## 单实例与多实例怎样协同

单实例在本机处理请求和后台工作。增加实例后，入口进程可能把调用转给持有连接或房间的进程。Fabric 负责发现成员和传输消息。各进程的内存仍相互独立。

扩容前，逐项确认任务、会话、缓存和限流计数是否需要全局共享。见[扩容步骤](../how-to/SCALING.md#扩容步骤)和[进程内数据的判定](../how-to/SCALING.md#进程内数据的判定)。

## 请求管线与进程生命周期

- 请求经过哪些检查，见 [Procedure](../reference/PROCEDURE.md)。
- 进程何时就绪、何时拒绝新工作，见[生命周期](../reference/SPEC.md#13-生命周期)。
- 了解连接复用、消息队列和停机的设计，见[框架设计](DESIGN.md)。

## 服务端交互界面（Livecell · SDUI · Fly）

[Livecell](../../crates/livecell/docs/LIVECELL.md) 在服务端保存页面状态，向浏览器发送局部更新。[SDUI](../../crates/livecell/docs/SDUI.md) 提供表单和表格等组件。[Fly](../../crates/livecell/docs/FLY.md) 用这些组件构建管理后台。

[文档首页](../README.md) · [Cedar 授权设计](AUTHZ-CEDAR-REDESIGN.md) · [多站点授权清单设计](AUTHZ-MULTI-SITE-MANIFEST.md) · [原型实测](AUTHZ-CEDAR-PROTOTYPE.md) · [OAuth 2.1 / OIDC 服务端设计](OAUTH-PROVIDER.md)
