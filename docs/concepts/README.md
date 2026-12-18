# 运行模型

一笔订单涉及几种不同的结果。买家要立即拿到订单号，邮件允许稍后送达，在线页面希望马上看到状态变化。先决定每一步能否重试、是否需要持久化、失败后由谁恢复，再选接口。

[选运行机制](#什么业务需求该选哪种能力) · [区分确认与完成](#订单在哪一步算成功) · [多实例](#单实例与多实例怎样协同) · [授权设计](#身份与授权) · [编译特性](../reference/CAPABILITIES.md)

## 什么业务需求该选哪种能力

| 需求 | 选择 | 一次调用能保证什么 |
| --- | --- | --- |
| 客户端等业务结果 | [Procedure](../reference/PROCEDURE.md) | 查询或写操作返回结果，订阅持续返回事件 |
| 读取原始请求、文件或自定义协议帧 | [HTTP](../reference/HTTP.md) 或 [WebSocket](../reference/WEBSOCKET.md) | 接收连接的进程处理请求 |
| 进程重启后仍要继续执行 | [Task](../../crates/runtime/docs/TASK.md) | 先[选用持久化后端](../reference/CONFIGURATION.md#任务存储的选择顺序)。收到任务 ID 只代表接纳，执行可能重试 |
| 每天定时生成账单 | [Cron](../guide/11-cron.md) | 调度器按日历触发任务 |
| 把计算交给工作进程，等结果再响应 | [dispatch](../guide/15-dispatch.md) | 调用方等待函数返回或超时 |
| 通知其他模块订单已创建 | [Event](../../crates/runtime/docs/EVENT.md) | 默认只投递到本进程，持久订阅交给任务队列 |
| 同一房间的消息必须逐条处理 | [Resident](../../crates/runtime/docs/RESIDENT.md) | 同一业务键的调用在归属进程内串行执行 |
| 推送给在线用户 | [Presence](../../crates/runtime/docs/PRESENCE.md) | 按连接位置投递，入队成功仍可能在断线时丢失 |
| 让其他系统可靠收到订单事件 | [Outbox](../../crates/plugins/docs/OUTBOX.md) 与 [Webhook](../../crates/plugins/docs/WEBHOOK.md) | 可在本地保留待发记录，远端按稳定编号排除重复 |

## 订单在哪一步算成功

| 动作 | 可以据此确认 | 还需要核对 |
| --- | --- | --- |
| 订单事务提交 | 业务数据已经写入 | 客户端未收到响应时，用原请求的幂等键查单 |
| 持久任务已入队 | 对应任务可以由执行者领取 | 任务是否完成，执行方中断后有没有重复调用下游 |
| 通知交给连接队列 | 发送方接收了消息 | 断线期间遗漏的变更，页面重新连接后要不要补查 |
| 回调接收方返回成功 | 对方已按协议应答 | 接收方是否已提交业务变更。重复投递时要核对去重记录 |

事务已超时与数据库已确认回滚是两个状态。需要区分它们时，见[事务超时实验](../guide/33-transaction-timeout.md)。完整订单处理可参照[业务场景](../how-to/COOKBOOK.md)。

## 状态归属与故障恢复

订单写库成功后，进程可能在发送邮件前退出。使用支持事务的 SQL 任务存储时，可以把订单和任务放进同一事务。任务执行时用订单号去重，避免重试导致重复发信。见[任务教程](../guide/10-tasks.md)。

在线页面可能错过推送。重新连接后，先拉取订单当前状态，再继续订阅。需要补发历史消息时，查[可靠推送](../../crates/plugins/docs/RELIABLE-PUSH.md)。

房间的内存状态随进程退出而消失。新进程可以接管后续消息，需要恢复的状态由业务存储。外部写入还要校验写入方是否仍有权更新。见[接管规则](../../crates/runtime/docs/RESIDENT.md)。

## 单实例与多实例怎样协同

单实例在本机处理请求和后台工作。增加实例后，入口进程可能把调用转给持有连接或房间的进程。Fabric 负责发现成员和传输消息。各进程的内存仍相互独立。

扩容前，逐项确认任务、会话、缓存和限流计数是否需要全局共享。见[扩容步骤](../how-to/SCALING.md#扩容步骤)和[进程内数据的判定](../how-to/SCALING.md#进程内数据的判定)。

入口流量和任务积压可以分别扩容。`web` 进程不执行和调度任务，`worker` 不提供主业务入口。部署模板也可以用分项开关拆分。详见[角色与实际监听](../../deploy/README.md#角色与实际监听)。

## 身份与授权

- [Cedar 授权设计](AUTHZ-CEDAR-REDESIGN.md)讨论单条记录授权、列表过滤和分页。早期方案的测量条件见[原型实测](AUTHZ-CEDAR-PROTOTYPE.md)。
- [多站点清单](AUTHZ-MULTI-SITE-MANIFEST.md)解释子站如何登记资源、角色和应用入口，如何判断总台是否已接受。
- [OAuth 与 OIDC](OAUTH-PROVIDER.md)解释签发方、客户端和资源服务的职责，区分令牌验签、撤销与内省。

## 请求管线与进程生命周期

- 请求经过哪些检查，见 [Procedure](../reference/PROCEDURE.md)。
- 进程何时就绪、何时拒绝新工作，见[生命周期](../reference/SPEC.md#13-生命周期)。
- 了解连接复用、消息队列和停机的设计，见[框架设计](DESIGN.md)。

## 服务端交互界面（Livecell · SDUI · Fly）

[Livecell](../../crates/livecell/docs/LIVECELL.md) 在服务端保存页面状态，向浏览器发送局部更新。[SDUI](../../crates/livecell/docs/SDUI.md) 提供表单和表格等组件。[Fly](../../crates/livecell/docs/FLY.md) 用这些组件构建管理后台。

网页还可以选择 [Web SSR](../../crates/plugins/docs/WEB-SSR.md) 或 [Vite 静态站点](../guide/31-frontend-vite.md)。页面进入原生应用后，执行位置、身份和资源更新见[客户端与页面设计](../design/README.md)。

[文档首页](../README.md) · [框架设计](DESIGN.md) · [快速开始](../guide/01-start.md)
