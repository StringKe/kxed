# 订阅断线补发

[官方插件](README.md)

需要恢复断线期间的事件时，为 `#[subscription]` 声明 `delivery = "reliable"`。客户端保存游标，在保留窗口内续订。详见[订阅协议](../../../docs/reference/SPEC.md#42-对外传输-_rpc)。

## 快速接入

- 单机开发：`reliable-push`（默认内存后端）；
- Redis / Valkey 共享后端：`reliable-push-redis` 或 `cluster-backends`；
- SQL 共享后端（SQLite / PostgreSQL / MySQL / TiDB）：`reliable-push-sql` 搭配对应 `seaorm-*` 驱动。

```toml
[dependencies]
futures-util = "0.3"
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["reliable-push-redis"] }
```

使用 Redis 时，分别配置连接和保留策略。`retention` 限制每个主题的记录条数，`ttl` 控制过期时间。

```toml
# config/redis.toml
url = "redis://127.0.0.1:6379"
```

```toml
# config/reliable_push.toml
backend = "redis" # 可选: "memory" | "redis" (别名 "valkey") | "database" (别名 "sql")
retention = 1024
ttl = "24h"
key_prefix = "kxed:push:"
```

示例写出了 `key_prefix`，写出后框架不再按应用名派生前缀。多个应用共用一套 Redis 时，删掉这一行或各写各的值。

改用 SQL 时，启用 `reliable-push-sql` 和对应的 `seaorm-*` 驱动，注册 [SeaOrmPlugin](SEAORM.md)。默认表为 `kxed_reliable_push_topics` 和 `kxed_reliable_push_events`。插件启动时会检查建表，也可把 `reliable_push_migrations()` 合入应用的 `Migrator::migrations()`。

多个应用共用数据库时，用 `with_table_prefix` 或 `with_tables` 分开表名。自行管理迁移时向 `reliable_push_migrations_with_tables` 传入同一套表名。已有日志系统可以用 `with_store` 传入实现了 `ReliablePush` 的存储。见 [插件构建与注册](../src/reliable_push/mod.rs)。

```toml
# config/database.toml
url = "postgres://app:secret@127.0.0.1:5432/app"
```

```toml
# config/reliable_push.toml
backend = "database" # 别名 "sql"
retention = 1024
ttl = "24h"
```

下例使用 Redis 后端。`topic` 中的 `{id}` 对应订单号。`pending()` 保持流打开，事件由 `ctx.publish()` 发送，见[断线重连测试](../../kxed/tests/reliable_push/main.rs)。示例省略了应用认证和订单权限检查，业务中要分别检查订阅与变更权限。

应用声明可靠订阅却漏注册 `ReliablePushPlugin` 时，[启动预检](../../runtime/src/procedure/transport/plugin.rs)会提示缺少插件并终止启动。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::redis::RedisPlugin;
use kxed::plugins::reliable_push::ReliablePushPlugin;
use kxed::prelude::*;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderTick {
    pub status: String,
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct WatchOrder {
    #[garde(length(chars, min = 1, max = 32))]
    pub id: String,
}

#[subscription(
    name = "orders.watch",
    topic = "orders.{id}",
    emits = OrderTick,
    delivery = "reliable",
    get = "/api/orders/{id}/events"
)]
pub async fn watch_order(_ctx: &AppCtx, _input: WatchOrder) -> Result<Streamed<OrderTick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct AdvanceOrder {
    #[garde(length(chars, min = 1, max = 32))]
    pub id: String,
    #[garde(length(chars, min = 1, max = 64))]
    pub status: String,
}

#[mutation(name = "orders.advance", post = "/api/orders/{id}/advance")]
pub async fn advance_order(ctx: &AppCtx, input: AdvanceOrder) -> Result<(), AppErr> {
    ctx.publish::<OrderTick>(&input.id, OrderTick { status: input.status }).await?;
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

只有客户端已处理完一条事件，才保存它的 `epoch` 和 `seq`。每个主题单独记录，避免第二个主题拿到第一个主题的序号。保留代际能区分主题重建前后相同的序号。

收到 503 `topic_lagged` 时先拉取完整快照，再用与快照对应的新游标订阅。不要反复提交同一个旧游标。代际变化、游标超前、历史过期、日志缺号或一次需补发超过 1024 条都可能触发该错误。增加 `retention` 并不会提高单次补发上限。

可以在测试环境订阅后断开，连续发布两条消息，再带最后处理成功的游标重连。应先收到断开期间的两条消息，后续实时消息的序号继续递增。另用已过期的游标检查客户端能否转到快照恢复。

## 配置

| 字段 | 默认值 | 约束 |
| --- | --- | --- |
| `reliable_push.backend` | `memory` | 内存、`redis`（别名 `valkey`）或 `database`（别名 `sql`） |
| `reliable_push.retention` | `1024` | 每个主题保留的条数，范围 `1..=100000` |
| `reliable_push.ttl` | `24h` | 必须大于零 |
| `reliable_push.key_prefix` | `kxed:push:` | Redis 键前缀。没有显式写这一项且应用配置了名称或 slug 时，实际使用 `<slug>:push:` |

- 内存最多保留 10,000 个活跃主题，重启后换代。
- 内存和 SQL 按单条事件的写入时间过期。SQL 在同一主题下次写入时清理过期行。长期停写的主题需安排清理。
- Redis 后端统一支持单机、主备、Sentinel 和 Cluster 四类拓扑，按主题闲置时间过期（每次写入续期整个主题，最小单位 1 秒）。`key_prefix` 与主题名均经 `escape_hash_tag` 转义，同一主题的序号、日志和代际键通过 `{topic:<escaped>}` 落在同一 Cluster 槽位，由原子 Lua 脚本执行追加与补发。
