# Domain Events 插件

`domain_events` 是 `kxed-plugins` 的官方跨服务领域事件插件，提供：

- **事务内 Outbox（`kxed_domain_outbox`）**：与业务写库在同一个数据库事务中原子提交，事务回滚时事件一起消失。
- **多实例安全 Outbox Relay 与死信队列（DLQ）**：基于跨方言原子条件 `UPDATE` 的租约抢占、`tokio::sync::Notify` 即时唤醒 + 轮询兜底、指数退避重试、租约超时回收、停机交还租约、死信查询与手工重投。
- **Mesh 事件总线与外部 Webhook 桥接**：在 `domain-events-mesh` feature 下通过 `MeshPlugin` 的 `_kxed.domain_event.v1` topic 扇出到各目标服务，对端离线或处理失败自动退避重试；同时支持挂载 `WebhookBridge` 回调桥接至 `SignedWebhookOutbox` 等外部通道。
- **消费端幂等 Inbox（`kxed_domain_inbox`）与乱序版本裁决（`kxed_domain_watermark`）**：按 `(consumer_group, source_service, event_id)` 唯一去重，并支持按 `(consumer_group, entity_key)` 记录 `(schema_version, source_updated_at_ms)` 水位，忽略乱序旧包、允许新版本或显式撤销标记覆盖。
- **历史事件重放（Replay）**：按 `event_name` 与 `occurred_at_ms` 时间窗口从 `kxed_domain_outbox` 重放已发送事件给指定 `consumer_group`，支持本地调用或通过 Mesh `_kxed.domain_event.replay.v1` RPC 远程触发。

## Feature 开关

| Feature | 说明 |
| --- | --- |
| `domain-events` | 核心插件、内存存储（`MemoryDomainEventStore`）、Relay、消费端订阅与分发 |
| `domain-events-sql` | 启用 SeaORM 持久化存储（`SqlDomainEventStore`）、事务写入 `emit_in_tx` 与托管迁移 `domain_events_migrations()` |
| `domain-events-mesh` | 启用 `MeshDomainEventTransport` 与 Mesh 内部 topic/RPC 动态注册 |

## 数据库迁移

启用 `domain-events-sql` 后，`DomainEventsPlugin::declare` 会自动向 `SeaOrmPlugin` 发布名为 `domain_events` 的 `PluginMigrations`（包含 `kxed_domain_outbox`、`kxed_domain_inbox`、`kxed_domain_watermark` 三张表），兼容 SQLite、PostgreSQL、MySQL 与 TiDB（MySQL/TiDB 索引内联，不使用 `CREATE INDEX IF NOT EXISTS`）。

如需手工集成迁移或在测试中初始化：

<!-- 不编译：需在开启 domain-events-sql 与 SeaORM 数据库连接上下文中运行 -->
```rust,ignore
use kxed_plugins::domain_events::{domain_events_migrations, SqlDomainEventStore};

// 并入应用 Migrator
let migrations = domain_events_migrations();

// 或在测试中幂等建表
SqlDomainEventStore::migrate(&db).await?;
```

## 配置项（`[domain_events]`）

```toml
[domain_events]
enabled = true
poll_interval = "1s"
lease_duration = "30s"
batch_size = 64
max_attempts = 8
base_backoff = "500ms"
max_backoff = "60s"
default_replay_limit = 500

[[domain_events.routes."orders.created"]]
consumer_group = "analytics-orders"
target_peer = "gw-analytics"
```

路由键 `"*"` 表示匹配全部事件名。

## 快速上手

### 1. 事务内发布 Outbox 事件

<!-- 不编译：需在业务请求处理器与已开启事务上下文中运行 -->
```rust,ignore
use kxed_plugins::domain_events::{AppCtxDomainEvents, OutboxMeta};
use sea_orm::TransactionTrait;

let tx = db.begin().await?;
// 1. 执行业务写库 ...
// 2. 同事务写入 Outbox
ctx.domain_events()
    .emit_in_tx_with(
        &tx,
        &order_created,
        OutboxMeta {
            entity_key: Some(order_created.order_id.clone()),
            schema_version: Some(1),
            ..Default::default()
        },
    )
    .await?;
tx.commit().await?;
ctx.domain_events().notify_relay();
```

### 2. 下游声明式订阅与版本裁决

<!-- 不编译：示意下游订阅回调与版本水位提取器注册 -->
```rust,ignore
use kxed_plugins::domain_events::{DomainEventsPlugin, VersionedKey};

let plugin = DomainEventsPlugin::new("gw-analytics")
    .with_subscribe::<OrderCreated, _, _>("analytics-orders", |event, _envelope| async move {
        // 幂等业务处理
        Ok(())
    })
    .with_subscribe_versioned::<OrderUpdated, _, _, _>(
        "analytics-orders-state",
        |event, env| {
            Some(VersionedKey {
                entity_key: event.order_id.clone(),
                schema_version: env.schema_version,
                source_updated_at_ms: env.source_updated_at_ms,
                force_override: event.revoked || env.force_override,
            })
        },
        |event, _env| async move { Ok(()) },
    );
```

### 3. 死信重投与历史重放

<!-- 不编译：需在注册了 DomainEventsPlugin 与 MeshPlugin 的运行时上下文中执行 -->
```rust,ignore
use kxed_plugins::domain_events::ReplayRequest;

// 死信查看与重投
let dead = ctx.domain_events().list_dead_letters(100).await?;
ctx.domain_events().retry_dead_letter(&dead[0].event_id).await?;
ctx.domain_events().retry_all_dead_letters().await?;

// 本地重放或跨 Mesh 请求源服务重放
let report = ctx
    .domain_events()
    .request_remote_replay(
        "gw-orders",
        ReplayRequest {
            event_name: "orders.created".to_owned(),
            consumer_group: "analytics-backfill".to_owned(),
            from_occurred_at_ms: Some(1_700_000_000_000),
            to_occurred_at_ms: None,
            limit: Some(500),
        },
    )
    .await?;
```
