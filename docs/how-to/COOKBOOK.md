# 常见业务场景

[操作指南](README.md)

| 场景 | 操作 |
| --- | --- |
| 定时执行 | [重启后接着倒计时](#倒计时与整点结算) · [恢复对象](#进程重启后自动重建) · [按时区开赛](#按-ist-整点开赛) |
| 对接第三方 | [嵌入 Mini App](#页面被-mini-app-嵌入) · [Webhook 去重](#webhook-按业务-id-去重) |
| 实时协作 | [只推送榜单变化](#榜单只推变化) · [切换操作设备](#同一账号只有一台设备能操作) |
| 版本切换 | [暂停定时计划](#临时停掉一个计划) · [把内部接口独立出来](#把内部接口独立出来) · [处理超时写入](#写入超时后核对订单) |
| 后台审批 | [双人复核](#双人复核) |

## 有状态实体

### 倒计时与整点结算

拍卖房间重启后，倒计时应继续，结算只能成功一次。

1. 把截止时刻和结算状态存入数据库，显示时用截止时刻减去当前时间。
2. 在 `impl Resident for AuctionRoom` 上标注 `#[resident(idle = "0s", tick = "1s")]`。`tick` 本身不会延长空闲时间。只对确实需要常驻的房间关闭空闲回收。
3. 在 `activate(ctx: &ResidentCtx)` 中用 `ctx.id()` 读取房间和截止时刻。已经过期时也要检查结算状态。
4. 到期时用同一个事务核对状态、校验 `ctx.fence()` 并写入结算结果。重复执行不能重复入账。

验证时在截止前重启进程。检查截止时间没变，数据库只出现一笔结算。完整声明见[房间教程](../guide/14-residents.md)和[周期回调](../../crates/runtime/docs/RESIDENT.md#31-周期回调-tick)。

### 进程重启后自动重建

默认在首次调用时才激活对象。要在启动或归属变化时恢复计时，给 `App::resident_roster::<AuctionRoom, _, _>` 提供查询函数。函数接收 `&AppCtx`，返回一个输出为 `Vec<String>` 的 Future，每一项是一个尚未结算的房间 ID。

框架从清单中选出归属本机、尚未激活的对象。重启后不发送任何房间请求，检查倒计时是否仍然触发结算。详见[获得归属后重建](../../crates/runtime/docs/RESIDENT.md#54-获得归属后重建)。

## 定时任务

### 按 IST 整点开赛

要在印度标准时间 18 点至 23 点每小时开赛，先配置[持久任务存储](../../crates/runtime/docs/TASK-STORAGE.md#facade-配置)，再注册计划。

<!-- 不编译：OpenMatchRound 是应用定义的任务，示例放在返回 Result 的启动函数中 -->
```rust,ignore
use kxed::prelude::*;

let schedule = CronSchedule::parse("CRON_TZ=Asia/Kolkata 0 0 18-23 * * *")?
    .with_misfire(CronMisfire::Skip);
let app = App::new().cron(schedule, OpenMatchRound);
```

`Skip` 在 `tasks.cron.misfire_grace` 内仍会补跑，默认宽限 1 分钟。必须准点开赛时，在任务内再次检查场次截止时间。用停机 30 秒和超过 1 分钟两种情况验证。[定时任务教程](../guide/11-cron.md)使用默认策略 `Latest`。

### 临时停掉一个计划

只暂停对账，用 `pause_cron` 指定计划标识。记录暂停前的最后一次执行，等到下一个触发点，确认没有新的自动触发。已经入队的任务仍可能执行。

手动触发独立于暂停状态。恢复时调用 `resume_cron`，按计划的补跑策略观察后续自动触发。若要停掉整台机器上的任务领取和调度，改用[实例排空](OPERATIONS.md#任务排空与恢复)。详见[计划控制](../../crates/runtime/docs/TASK.md#暂停和恢复计划)。

## 对外接口

### 把内部接口独立出来

让内部调用者连接具名监听，公开端口只挂对外路由。先在回环地址验证一次成功请求，再从主端口访问相同路径并确认没有暴露。最后分别发送刚好达到请求体上限和多一个字节的请求。完整示例见[独立 JSON-RPC](../guide/32-jsonrpc-listener.md)。

只有特定后台进程应该提供接口时，显式设置角色并核对实际监听地址。容器服务名和角色的区别见[部署说明](../../deploy/README.md#角色与实际监听)。

### 页面被 Mini App 嵌入

1. 对 iframe 宿主，在 `livecell.content_security_policy` 的 `frame-ancestors` 中列出允许的来源，保留其他指令。
2. 在目标 WebView 中打开页面，检查登录、WebSocket 握手和一次需要授权的操作。
3. 禁用第三方 Cookie 后再测。若登录态丢失，检查宿主和页面的会话传递。内置 Livecell 客户端建立连接时不会附加自定义 Bearer 子协议。

自定义 WebSocket 客户端和协议见[WebSocket 参考](../reference/WEBSOCKET.md)。

### Webhook 按业务 id 去重

同一笔支付重新投递时，签名和时间戳可能不同。要避免重复记账，用验签后取得的业务事件 ID 去重。

1. 用 `VerifiedWebhook<S>` [验证签名](../reference/CRYPTO.md#webhook)，从已验证的正文中读取事件 ID。
2. 在数据库建立唯一约束，例如「支付渠道、商户、事件 ID」。
3. 在同一事务中插入事件并更新订单。提交成功后再应答。写入失败时回滚并返回错误，让上游可以重试。
4. 若命中已提交事件的唯一键，直接返回成功。其他数据库错误不能当作重复事件。

`Cache::once` 可以拦截相同 `replay_key` 的重复投递。处理失败时它会释放占位。重签名可能改变这个键，数据库仍需保证幂等。

验证时让首次订单更新失败，再投递两次相同事件。第二次应成功，第三次不应再记账。

### 写入超时后核对订单

客户端在创建订单时给本次操作分配一个幂等键。服务端将该键和订单结果放在同一事务中，后续通知写入 [Outbox](../../crates/plugins/docs/OUTBOX.md)。把外部调用放到提交后，避免事务重放时重复通知。

- 事务体超时且已确认回滚时，可按业务规则用原键重试。先用[超时教程](../guide/33-transaction-timeout.md)核对剩余记录。
- 提交结果不明、连接被隔离或客户端没收到响应时，先从主库按原键查单。再次提交也要由唯一约束保证同一操作只生成一笔订单。
- 通知已入队却没有送达时，分别查询投递记录、投递器和接收方处理结果。重发使用原消息编号。

## 实时推送

### 榜单只推变化

合并短时间内的更新，给每批增量附上递增的 `state_version`。客户端只合并连续版本。重连或发现版本缺口时，通过查询接口重新获取全量快照。

测试时跳过一个版本，确认重新拉取后榜单与服务端一致。大快照不要直接广播，先核对[消息大小限制](../reference/LIMITS.md)。

## 多端协同

### 同一账号只有一台设备能操作

启用 `session-lease`，注册 `CachePlugin` 和 `DeviceLeasePlugin`。多实例部署时使用共享 Redis。

1. 按已认证的 `Uid` 和设备标识调用 `acquire`。保存返回的 `Lease`，心跳时调用 `renew(&lease, ttl)`。
2. 在服务端核对写入者仍持有有效租约。收到 `device_lease_lost` 时停止写入并重新查询持有者。
3. 用户确认切换后，调用 `takeover(&uid, device, ttl)`。成功时返回新租约。并发冲突时先刷新持有者。

接管可能断开同一 UID 的所有连接，包括新设备。客户端重连后要重新检查租约。用两台设备交替操作，确认旧设备不能继续写入。详见[设备租约](../../crates/plugins/docs/DEVICE-LEASE.md)。

## Fly 后台

### 双人复核

```mermaid
flowchart LR
    d["draft（草稿）"] -- "提交动作：记录 submitted_by" --> p["pending（待复核）"]
    p -- "审批动作：核对 viewer.id != submitted_by" --> a["approved（已生效）"]
```

1. 提交时保存 `submitted_by`。审批时从 `Viewer` 取当前管理员 ID，与提交者相同则返回 403。
2. 在事务中检查状态仍为 `pending`，再改为 `approved`。并发审批时，用条件更新或乐观锁确保只有一个人能成功。
3. 用 `#[audit(history)]` 或 `audit::record` 在同一事务中记录提交者与审批人。

在浏览器中分别用申请人和另一名有权审批的用户打开同一记录，验证本人审批、第二人审批、重复审批。撤销审批权后，从已打开的页面再提交一次，核对拒绝状态、数据库和审计记录。只有第二人首次审批能改变状态。参见 [Fly 资源](../../crates/livecell/docs/FLY.md)和[审计历史](../reference/AUDIT.md#变更历史)。
