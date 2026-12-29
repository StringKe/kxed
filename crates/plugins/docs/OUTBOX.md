# 投递已提交的待发消息

[官方插件](README.md)

Outbox 在业务事务里保存待发记录，后台投递器在提交后领取并发送。数据库提交和远端接收分两步完成。投递器在远端成功后、写回本地结果前中断，记录仍可能被再次领取。需要把稳定的消息编号传给下游去重。

## 先选投递方式

| 需求 | 入口 | 应用负责的部分 |
| --- | --- | --- |
| 发布领域事件 | [Domain Events](DOMAIN-EVENTS.md) | 在业务事务内写事件，消费者处理重复与顺序 |
| 发站内信、邮件、短信或推送 | [Notify](NOTIFY.md) | 声明收件人、渠道和内容，按渠道核对结果 |
| 给第三方发带签名的 HTTP 回调 | [Webhook](WEBHOOK.md) | 调用 `enqueue`，启动投递循环，选择签名和重试策略 |
| 同步搜索索引 | [Search Sync](SEARCH-SYNC.md) | 注册索引映射，记录变更并监控同步积压 |
| 自定义业务表、协议或租约 | `kxed::plugins::outbox` | 自行实现入队、领取、结果写回、死信与停机交接 |

直接使用通用组件需开启 `outbox`。该模块提供策略、租约和循环函数。应用要自行选择存储与表结构，没有需要单独注册的通用 Outbox 插件。

使用 `kxed-plugins` 时，`outbox-sql` 提供 `kxed_plugins::outbox::sql::SqlLeaseTable`，配合对应的 SeaORM 数据库驱动使用。主包的 `kxed::plugins::outbox` 只重新导出[公共调度接口](../../kxed/src/plugins/outbox.rs)。使用现成业务插件时，按各自的文档启用 SQL 存储并注册迁移。

## 自定义领取与回写

1. 在同一笔业务事务中写业务状态与待发记录。把消息编号、目标、载荷和下一次允许领取的时间持久化。事务提交后再发唤醒信号。
2. 每个实例持有一个 `LeaseOwner`。用 `generated(tag)` 或 `with_prefix(prefix)` 创建，每轮调用 `next_token()` 获取新的领取令牌。只领取到期、未被其他有效租约占用的记录。
3. 使用稳定的消息编号发送。回写成功、延后重试、移至死信或归还租约时，检查令牌仍属于本轮。若记录已被其他实例接管，停止用旧结果覆盖它。
4. 下游已接收但结果无法确认时，先查询下游记录。仅在可以安全重发时安排下一次投递。

下面的策略适合演示四分之三的轮次预算。轮询间隔、批量、最大尝试次数、租约和退避都由调用方选择。

<!-- 不编译：独立业务包需要启用 kxed 主包的 outbox 特性。 -->
```rust,ignore
use kxed::plugins::outbox::{BackoffSchedule, LeaseOwner, OutboxRelayPolicy};
use std::time::Duration;

let policy = OutboxRelayPolicy::new(
    Duration::from_secs(3),
    32,
    5,
    Duration::from_secs(40),
    BackoffSchedule::new(Duration::from_secs(1), Duration::from_secs(60)),
);
let owner = LeaseOwner::generated("billing");
assert_ne!(owner.next_token(), owner.next_token());
assert_eq!(policy.round_budget(), Duration::from_secs(30));
assert_eq!(policy.release_fallback(), Duration::from_secs(10));
assert_eq!(policy.backoff(3), Duration::from_secs(4));
```

`BackoffSchedule` 从第一次失败开始按两倍递增，到达上限后保持不变。默认不加抖动，可通过 `with_jitter` 选择 `JitterMode`。轮次预算供调用方安排单批投递，单个网络请求还应单独限制超时。

## 判断投递结果

`DeliveryDisposition` 表达一次投递后的决定。自定义投递器负责把决定写回存储。现成插件的渠道和传输层有各自的错误映射。

| 结果 | 下一步 |
| --- | --- |
| `Delivered` | 确认完成，保留收据或删除待发记录 |
| `Retry` | 在剩余尝试次数内按退避计划重试 |
| `RetryAfter` | 按指定延时重新安排，例如上游给出限流等待时间 |
| `DeadLetter` | 停止发送，记录无法处理的原因 |
| `Uncertain` | 停止自动重发，保存带 `[uncertain]` 前缀的原因，按消息编号对账 |

只有 `Retry` 和 `RetryAfter` 允许自动重试。`is_dead_letter()` 包括 `Uncertain`，可再用 `is_uncertain()` 细分。`dead_letter_reason()` 统一生成诊断文字。对账后若下游已有记录，补记本地结果。若确认未送达，沿用原编号重发。

## 运行、唤醒和停机

| 循环 | 适用方式 | 空闲与失败处理 |
| --- | --- | --- |
| `run_relay_loop` | 用取消信号驱动轻量循环 | 等待本地唤醒或轮询。中断在途轮次时调用提供的交接回调 |
| `run_managed_relay_loop` | 持租约的投递器，需要停机宽限和归还租约 | `Busy` 立即续跑，`Idle` 等待，`Stalled` 或错误按策略退避 |
| `run_managed_worker_loop` | 需响应 `BackgroundDrain` 暂停与恢复的周期任务 | 合并本地与外部唤醒。`ManagedWorkerConfig` 默认隔 3 秒轮询，连续失败从 500 毫秒退避到 30 秒 |

停机时用 `StopGate::stop_by(round, release)` 发布两个截止时刻。停止领取新记录，允许当前轮次执行到 `round`。清理时可用 `surrender_with_deadline` 限制还租时长。`StopBudget` 保证 `release` 不早于 `round`。未能及时归还的记录，需要其他实例在租约到期后接管。

跨进程唤醒要再开 `redis`，支持单机、主备、Sentinel 和 Cluster。生产者用 `RedisWakeupBus::notify()` 同时通知本进程和 Redis，消费者用同一频道创建 `RedisWakeupSubscriber`，停止时调用 `close()` 回收订阅连接。

非 Cluster 模式使用 `PUBLISH` / `SUBSCRIBE`。Cluster 模式优先使用 Sharded Pub/Sub（`SPUBLISH` / `SSUBSCRIBE` 配合 `{<escaped_channel>}` 标签，可用 `is_sharded()` 查询），服务端不支持时回退到全局 `PUBLISH` / `SUBSCRIBE` 并记住这个结果。断线重连或拓扑变更后，订阅者自动重订并补扫一次。连接任务退出或订阅降级时，仍有轮询兜底。

内置的 `DomainEventsPlugin`、`NotifyPlugin` 与 `SearchPlugin` 检测到 `RedisPlugin` 时，按 `app.slug` 派生隔离频道，自动接入这条唤醒通道。这三个插件和 `RollupsPlugin` 的后台循环都响应 `BackgroundDrain` 排空。

## 如何验证恢复

- 回滚业务事务，确认待发记录也没有提交。随后提交一次并主动丢弃唤醒信号，确认轮询仍能找到待发记录。
- 在领取后暂停一个实例，待租约过期后由另一个实例接管。恢复旧实例，确认旧令牌不能改写新结果。可对照 [Webhook SQL 租约测试](../src/webhook/tests_sql/mod.rs)。
- 对下游已接收但本地未确认的情况，检查死信和下游收据。配置人工核对的渠道应保留 `[uncertain]`，避免重复发送。
- [托管循环测试](../src/outbox/relay/tests.rs)覆盖满批续跑、停机中断和有界还租。[SQL 领取实现](../src/outbox/sql/mod.rs)给出了整数键和字符串键两种入口。
