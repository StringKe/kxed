# 可靠订阅补发

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为声明了 `delivery = reliable` 的流式 `#[subscription]` 契约提供单调递增序号分配与有界历史事件保留日志，支持客户端网络闪断重连后按 `resume_from` 序号无损补发漏掉的事件帧。协议规范见 [产品规格第 4.2 节](../../../docs/SPEC.md#42-对外传输-_rpc)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的可靠推送特性：

- 单机开发：`reliable-push`（默认内存后端）；
- Redis / Valkey 共享后端：`reliable-push-redis` 或 `cluster-backends`；
- SQL 共享后端（SQLite / PostgreSQL / MySQL / TiDB）：`reliable-push-sql` 搭配对应 `seaorm-*` 驱动。

独立组装可依赖 `kxed-plugins = { version = "0.0.15-alpha", features = ["reliable-push"] }`：

```toml
[dependencies]
kxed = { version = "0.0.15-alpha", features = ["reliable-push-redis"] }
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

## 核心机制与配置项

### 发布、重连补发与去重衔接

1. **原子编号落盘**：业务调用 `ctx.publish::<E>(key, event)` 时，若目标主题被可靠订阅消费，框架先向本插件申请单调递增序号 `seq` 并写入保留日志，再经 `TopicBus` 广播携带 `seq` 的实时帧。
2. **断线无损续接**：客户端重连时在请求中携带上次收到的最后序号 `resume_from`（WebSocket 调用帧传 `resume_from`，SSE 自动携带标准 `Last-Event-ID` 头），服务端先按序补发 `resume_from` 之后的历史帧，再平滑切换至实时流并按序号自动去重。
3. **落后越界与重置保护**：以下任意一种情形都会立即以 503 `topic_lagged` 结束订阅流，引导客户端重新拉取一次全量业务快照后再订阅：
   - 客户端断线过久，导致 `resume_from` 已被 `retention` 窗口挤出或超过 `ttl` 过期清理；
   - 单次需补发条数超过上限（1024 条）；
   - `resume_from > latest`（例如 Redis 键过期清库、或单机重启后服务端序号归零或小于客户端持有的旧游标），防止静默返回空列表导致客户端漏消息。

### 配置说明

- `reliable_push.backend`：`"memory"`（默认，序号与日志保存在单实例内存，最多缓存 `10,000` 个活跃主题，重启归零，仅限单机或测试）、`"redis"`（别名 `"valkey"`，经单段 Lua 脚本原子执行 `INCR` + `RPUSH` + `LTRIM` + `EXPIRE`，跨实例与重启后序号连续共享，需注册 `RedisPlugin`）或 `"database"`（别名 `"sql"`，基于 `SeaOrmPlugin` 在事务内原子递增序号并维护 `kxed_reliable_push_topics` / `kxed_reliable_push_events`，兼容 SQLite / PostgreSQL / MySQL / TiDB；连内存 SQLite 时视为进程内存储面）。
- `reliable_push.retention`：每个主题最多保留的最近事件条数（默认 `1024`，范围 `1..=100000`）。
- `reliable_push.ttl`：保留日志的存活时长（默认 `"24h"`，支持标准时长文本如 `"5m"`，必须大于 `0`）；超过该时长的日志条不再参与补发（Redis 后端按秒取 `EXPIRE`，不足 1 秒按 1 秒计）。
- `reliable_push.key_prefix`：Redis 后端键名前缀（默认 `"kxed:push:"`；配了 `app.slug`/`app.name` 且未显式覆盖时自动派生 `<slug>:push:`）。
