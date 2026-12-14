# 订阅断线补发

需要恢复断线期间的事件时，为 `#[subscription]` 声明 `delivery = reliable`。客户端保存游标，在保留窗口内续订。详见[订阅协议](../../../docs/reference/SPEC.md#42-对外传输-_rpc)。

## 快速接入

- 单机开发：`reliable-push`（默认内存后端）；
- Redis / Valkey 共享后端：`reliable-push-redis` 或 `cluster-backends`；
- SQL 共享后端（SQLite / PostgreSQL / MySQL / TiDB）：`reliable-push-sql` 搭配对应 `seaorm-*` 驱动。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["reliable-push-redis"] }
```

在应用配置文件中设置保留日志后端、每个主题的缓存条数与事件存活时长：

```toml
[redis]
url = "redis://127.0.0.1:6379"

[reliable_push]
backend = "redis" # 可选: "memory" | "redis" (别名 "valkey") | "database" (别名 "sql")
retention = 1024
ttl = "24h"
key_prefix = "kxed:push:"
```

若使用 SQL 后端（需注册 `SeaOrmPlugin` 并开启 `reliable-push-sql` 与对应 `seaorm-*` 驱动），启动时会自动幂等创建 `kxed_reliable_push_topics` 与 `kxed_reliable_push_events` 两张表（也可经 `reliable_push_migrations()` 并入应用 `Migrator::migrations()`）：

```toml
[database]
url = "postgres://app:secret@127.0.0.1:5432/app"

[reliable_push]
backend = "database" # 别名 "sql"
retention = 1024
ttl = "24h"
```

注册 `ReliablePushPlugin::new()`，即可定义并发布 `delivery = reliable` 的可靠实时订阅（若应用声明了可靠订阅但漏注册本插件，启动预检会直接报错 `a delivery = reliable subscription needs the ReliablePush plugin`）：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::redis::RedisPlugin;
use kxed::plugins::reliable_push::ReliablePushPlugin;
use kxed::prelude::*;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderTick {
    pub status: String,
}

impl TopicEvent for OrderTick {
    const TOPIC: &'static str = "orders.status";
}

#[subscription(name = "orders.watch", delivery = reliable)]
pub async fn watch_order(ctx: &AppCtx, order_id: i64) -> Result<TopicStream<OrderTick>, AppErr> {
    ctx.subscribe_topic::<OrderTick>(&order_id.to_string()).await
}

#[mutation(name = "orders.advance", post = "/api/orders/{order_id}/advance")]
pub async fn advance_order(ctx: &AppCtx, order_id: i64, status: String) -> Result<(), AppErr> {
    ctx.publish(&order_id.to_string(), OrderTick { status }).await?;
    Ok(())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(RedisPlugin::new())
        .plugin(ReliablePushPlugin::new())
        .run()
        .await
}
```

## 断线后恢复订阅

1. 服务端先记录主题代际 `epoch` 和递增序号 `seq`，再广播事件。
2. SSE 重连用 `Last-Event-ID: <epoch>:<seq>`，也接受纯数字序号。WebSocket 和 TCP 使用 `resume_from` 和可选的 `resume_epoch`。
3. 服务端检查代际和序号连续性，补发游标之后的记录，再转到实时订阅并按序号去重。

收到 503 `topic_lagged` 时先拉取完整快照，再用新游标订阅。常见原因包括代际变化、游标超前、历史过期、日志缺号或一次需补发超过 1024 条。

## 配置

| 字段 | 默认值 | 约束 |
| --- | --- | --- |
| `reliable_push.backend` | `memory` | 内存、`redis`（别名 `valkey`）或 `database`（别名 `sql`） |
| `reliable_push.retention` | `1024` | 每个主题保留的条数，范围 `1..=100000` |
| `reliable_push.ttl` | `24h` | 必须大于零 |
| `reliable_push.key_prefix` | `kxed:push:` | Redis 键前缀，配置应用名或 slug 后可派生为 `<slug>:push:` |

- 内存最多保留 10,000 个活跃主题，重启后换代。
- 内存和 SQL 按单条事件的写入时间过期。SQL 在同一主题下次写入时清理过期行。长期停写的主题需安排清理。
- Redis 按主题闲置时间过期。每次写入都续期整个主题，最小单位为 1 秒。
