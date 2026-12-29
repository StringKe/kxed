# 跨服务领域事件

[官方插件](README.md)

需要让其他服务看到已提交的业务变更时，用 `emit_in_tx` 将事件和业务记录放进同一事务。回滚时两者都不保留。

## Feature 开关

按用途启用下列 feature。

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
# config/domain_events.toml
enabled = true
poll_interval = "1s"
lease_duration = "30s"
batch_size = 64
relay_concurrency = 8
max_attempts = 8
base_backoff = "500ms"
max_backoff = "60s"
default_replay_limit = 500

[[routes."orders.created"]]
consumer_group = "analytics-orders"
target_peer = "analytics"

[cleanup]
enabled = false
interval = "5m"
batch_size = 1000
max_batches_per_round = 100
batch_interval = "100ms"
lease_duration = "60s"
# outbox_retention = "7d"
# inbox_retention = "14d"
# watermark_retention = "90d"
```

路由键 `"*"` 表示匹配全部事件名。`enabled = true` 且配置了出站路由时，服务进程需要一个投递通道：已注册且 `mesh.enabled = true` 的 `MeshPlugin`、用 `with_transport` 传入的自定义通道，或用 `with_webhook_bridge` 注册的桥接。三者都没有时，预检（`check_config`）和启动都报配置错误，避免框架退回 `NoopTransport` 丢事件。`migrate up` 等一次性命令进程不启动投递循环，跳过这项检查。没有出站路由的纯消费端照常启动。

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

一次事务要写多条事件时，用 `insert_outbox_batch_in_tx` 传入一组 `NewOutboxRecord`，每 500 条合成一条插入语句，不读回写入的行。任意一条失败会返回错误，由调用方回滚。自定义表名用 `insert_outbox_batch_in_tx_with_table`。

中继（Relay）是把 Outbox 里的事件投递出去的后台任务。中继认领到期事件时带一个时间下界，跳过早已投递完、数据库还没压实的旧索引键。下界只在到期的事件全部取完后前移，有积压时停在原处。每个实例启动后的第一轮与此后每 2 分钟一次不带下界，停机很久后的积压在第一轮就能取到；租约过期且次数耗尽的崩溃遗留行同样只在无下界轮次统一置死信，避免常规轮次重复执行清扫。提交很晚的旧事件，以及持有者崩溃后留下的旧租约，最多晚 2 分钟加一次轮询间隔被取到。

投递成功的事件由中继在共享缓冲中按条数或 1 秒间隔批量标记为 `sent`（单条 `UPDATE ... WHERE lease_owner = ? AND id IN (...)`），停机时先将已投递未冲刷的记录落库，再交还剩余租约。

单轮领满 `batch_size` 且至少投递成功 1 条时，中继立即继续下一轮，不等 `poll_interval`；整批失败时仍按 `poll_interval` 等待，避免对端不可用时持续空转。不同顺序键的分组按 `relay_concurrency`（默认 `8`，须大于 `0`）并发投递，单轮内同一顺序键的记录按 `id` 串行投递：

- **顺序承诺**：正常情况下按序；前一条晚提交时可能被后一条越过（晚到的事件仍会照常投递，不会卡住也不会丢弃）；要严格先后的消费者须启用版本水位裁决（`with_subscribe_versioned` / `LatestPerEntity`）或自行按业务版本号判断。
- **顺序键与旧数据边界**：有效顺序键依次取 `partition_key`（非空）、`entity_key`（非空）、`event_id`。新写入在有效键不超过 128 字符时同步归一化写入 `partition_key`；超过 128 字符的 `entity_key`（最高保留原有 255 字符上限）不截断也不报错，保留在 `entity_key` 中，与存量空串 `partition_key` 行一样按回退规则参与同键判断。旧数据里 `partition_key` 或 `entity_key` 仅含制表符（`\t`）、全角空格（`\u{3000}`）这类空白字符的键不保证同键顺序。
- **前一条未完成时后一条等待**：对已提交且位于当前认领窗口内的事件，同一顺序键的前一条还是 `pending` 时，后一条通常不会越过它。`pending` 包括正在投递、持有有效租约和等待退避重试。其他顺序键不受影响。例外是上面说的晚提交和旧空白键，晚提交也包括比中继空领更晚、并落在时间下界之前的事件。单个实例可以一次认领同一个键的多条连续事件并按序投递。前一条失败进入退避时，中继停止投递这个键的后续事件，并退还剩余记录的租约。
- **死信与重投语义**：前一条在确认成功（`sent`）或耗尽重试转入死信（`dead_letter`）后放行同键后续事件。事件进入死信后，后续人工调用 `retry_dead_letter` 重投时会晚于已放行的后续事件送达。
- **MySQL 同键大积压读取量**：在 MySQL 上，同一顺序键出现大量积压时，单轮认领的读取量（`Handler_read_next`）会随积压规模增长，需控制单键积压深度。
- **索引迁移与滚动升级顺序**：同键判断依赖非唯一索引 `kxed_domain_outbox_partition (status, partition_key, id)`（自定义表前缀对应 `idx_<表名>_partition`）。启动检查、领取前校验与迁移均按完整列和顺序核对，同名但列或顺序不符时直接报错并保留原索引，不会自动删索引。全新建表会随表创建该索引；**对于存量已有表，该索引只在显式数据库迁移（`migrate up`）中创建，服务启动期的自动迁移（即便 `database.auto_migrate` 为默认 `all`）不会给存量表补建该索引，也不会跳过建索引而标记版本已执行**，缺失时直接报错拒绝启动。**发布顺序须先完成显式迁移，再滚动替换应用实例。** 滚动升级期间新旧版本中继混跑时，旧版中继仍会越过同键前序事件；全部实例换成新版并排空旧租约后，「前一条未完成时后一条等待」才生效，晚提交和旧空白键仍是例外。

### 2. 下游声明式订阅与版本裁决

<!-- 不编译：示意下游订阅回调与版本水位提取器注册 -->
```rust,ignore
use kxed_plugins::domain_events::{DomainEventsPlugin, VersionedKey};

let plugin = DomainEventsPlugin::new("analytics")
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
    )
    .with_subscribe_ctx::<OrderCreated, _, _>("analytics-with-db", |ctx, event, _env| async move {
        // 直接从 AppCtx 获取数据库连接或其他插件状态，无需手写 OnceLock 桥接
        let _db = ctx.state::<sea_orm::DatabaseConnection>();
        let _ = event;
        Ok(())
    });
```

启用 `domain-events-sql` 后，如果消费动作也要写同一个库，用 `with_subscribe_in_tx` 或 `with_subscribe_versioned_in_tx`。处理函数接收 `&DatabaseTransaction`、事件和 `DomainEventEnvelope`，用 `Box::pin(async move { … })` 返回异步结果。需要请求上下文时改用带 `_ctx` 后缀的版本。

业务 SQL 要用回调传入的事务执行，才能和 Inbox 去重记录、版本进度一起提交或回滚。另开的连接或外部 HTTP 请求不在这个事务内。参见 [订阅签名](../src/domain_events/plugin/subscribe.rs) 和 [重放测试](../src/domain_events/tests/inbox_replay.rs)。

事务内订阅的处理函数写法如下。写库语句用传入的 `tx` 执行，返回错误时去重记录和业务数据一起回滚，发布方稍后重投。

<!-- 不编译：摘自 ../src/domain_events/tests/mesh_loopback.rs，需在事务内订阅注册处使用 -->
```rust,ignore
Box::pin(async move {
    tx.execute_raw(Statement::from_sql_and_values(
        tx.get_database_backend(),
        "INSERT INTO analytics_orders (order_id, amount_cents) VALUES (?, ?)",
        vec![evt.order_id.into(), evt.amount_cents.into()],
    ))
    .await
    .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok(())
})
```

四个事务内方法按两项需要区分。要 `AppCtx` 用带 `_ctx` 的版本，要按实体版本丢弃旧事件用带 `versioned` 的版本。

### 在代码里声明路由和桥接本机事件

路由决定一个事件投给哪个服务的哪个消费组。除了配置文件，也可以用 `with_route(event_name, consumer_group, target_peer)` 写在代码里。

应用里已有的 `#[event]` 事件要跨服务时，用 `bridge_event::<OrderPaid>("billing.order.paid.v1")` 登记对外名字。登记本身不转发，要在本机订阅函数里调用 `forward_bridged`。

<!-- 不编译：需启用 DomainEventsPlugin 并登记 bridge_event，OrderPaid 由应用定义 -->
```rust,ignore
#[on(OrderPaid)]
async fn publish_order_paid(ctx: &AppCtx, event: OrderPaid) -> Result<(), DomainEventError> {
    ctx.domain_events().forward_bridged(&event).await?;
    Ok(())
}
```

没有登记的事件返回 `Ok(None)`。这条路径在事务提交后才写 Outbox，两步之间进程退出会丢事件。不能丢时改在业务事务里用 `emit_in_tx`，对外名字写在 `#[event(name = "..")]` 上。事件名和载荷在运行时才知道时用 `emit_named(name, payload_json, meta)`。

### 接入自定义入站通道

用 Mesh 时框架自动接收事件。事件从别的通道进来时，例如自己实现的消息队列消费者，把它还原成 `DomainEventEnvelope` 交给 `dispatch_inbound`。它走同一套去重和版本裁决。

- 返回值按订阅给出 `Processed`、`DuplicateSkipped` 或 `StaleIgnored`。任一处理函数出错时返回 `Err`，通道应当稍后重投。
- 需要知道跳过原因和当前版本进度时用 `dispatch_inbound_with_receipts`。
- `inbox_stats()` 返回本进程启动以来处理、重复和过期的条数。
- 信封指定了 `target_consumer_group`，本地却没有这个消费组时，返回 `ConsumerGroupNotFound`。只有已经处理过的事件例外。

### 3. 死信重投与历史重放

<!-- 不编译：需在注册了 DomainEventsPlugin 与 MeshPlugin 的运行时上下文中执行 -->
```rust,ignore
use kxed_plugins::domain_events::ReplayRequest;

// 死信查看与重投
let dead = ctx.domain_events().list_dead_letters(100).await?;
if let Some(record) = dead.first() {
    ctx.domain_events().retry_dead_letter(&record.event_id).await?;
}

// 跨 Mesh 请求源服务重放
let report = ctx
    .domain_events()
    .request_remote_replay(
        "orders",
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

## 重试与重放

多实例按 [Outbox 租约](OUTBOX.md) 分担投递。默认的内存存储 `MemoryDomainEventStore` 只在单个进程内可见，生产环境请启用 `domain-events-sql`。集群、`server.multi_process = true` 或拆分 `web` 与 `worker` 时，框架发现仍在用内存存储时默认拒绝启动。注册 `RedisPlugin` 且启用 `redis` 特性时，`notify_relay()` 自动通过 `RedisWakeupBus` 唤醒远端 `worker` 的 Relay。接收方离线或处理失败时退避重试，租约过期后其他实例可重新领取。用 `DomainEventsPlugin` 的 `with_max_attempts`、`with_backoff`、`with_max_backoff` 或 `with_retry_policy` 调整重试策略，保留配置中的路由。

| 目的 | 入口 | 对现有记录的影响 |
| --- | --- | --- |
| 修复失败后补发 | `list_dead_letters` 查明范围，`retry_dead_letter` 指定事件，`retry_all_dead_letters` 处理全部死信 | 重新进入投递流程 |
| 重建下游数据 | 源服务用 `replay`，跨服务用 `request_remote_replay` 请求 Mesh 方法 `_kxed.domain_event.replay.v1` | 将已发送的事件定向交给指定消费组 |
| 核对缺口 | `query_history` | 只读，不触发投递 |

消费端按 `(consumer_group, source_service, event_id)` 去重。版本化订阅还按 `(consumer_group, entity_key)` 比较版本和更新时间。若要从头构建独立的数据副本，先注册新的消费组并指向独立目标，避免既有去重记录跳过历史事件。

### 分页核对历史记录

<!-- 不编译：在已经取得 AppCtx 的异步处理函数中查询 -->
```rust,ignore
use kxed_plugins::domain_events::OutboxHistoryQuery;

let mut query = OutboxHistoryQuery {
    event_name: "orders.created".to_owned(),
    entity_key_prefixes: vec!["order:".to_owned()],
    limit: Some(100),
    ..Default::default()
};
let page = ctx.domain_events().query_history(query.clone()).await?;
if page.has_more {
    query.cursor = page.next_cursor;
    let next = ctx.domain_events().query_history(query).await?;
}
```

- 必填 `event_name`。默认只看 `Sent`，需要死信时设 `include_dead_letter = true`，也可以在 `statuses` 明确列出状态。
- 时间按毫秒计算，包含 `from_occurred_at_ms`，不含 `to_occurred_at_ms`。同时指定时起点必须小于终点。实体键匹配任一非空前缀即可，不筛选时传空列表。
- 没传 `limit` 时取 `default_replay_limit`，默认 500 条。传 0 报错，超过 1000 按 1000 处理。结果按 `(occurred_at_ms, id)` 升序排列，翻页时保持筛选条件不变并传回完整游标，避免漏掉同一毫秒内的其他事件。

查询规则见 [历史查询实现](../src/domain_events/history.rs) 和 [分页测试](../src/domain_events/tests/history_query.rs)。

## 三张表按期清理

领域事件三张表（`outbox`、`inbox`、`watermark`）默认不自动删除。需要控制表体积时，在 `[domain_events.cleanup]` 中开启 `enabled = true` 并为目标表显式配置保留期：

- **Outbox（`outbox_retention`）**：按随时间递增的雪花主键 `id` 顺序分批读取，仅删除 `status = 'sent'` 且超过保留期的已发送记录，未发送（`pending`）与死信（`dead_letter`）永不删除；遇到首条未过期记录即停止扫描，跳过死信时携带 `id` 游标。
- **Inbox（`inbox_retention`）**：先经 `MIN(consumer_group)` 跳跃扫描枚举消费组，再按既有索引 `(consumer_group, processed_at_ms)` 范围扫描删除超过保留期的幂等记录。保留期须长于发布方最长重试与人工重放窗口，否则重放的旧事件会被视为新事件重复处理。
- **Watermark（`watermark_retention`）**：默认关闭不删；仅当应用显式配置后，按主键 `(consumer_group, entity_key)` 游标跨轮分段慢扫清理长时间未更新的实体水位，避免整表扫描与额外索引写入开销，删除前带时间守卫防止误删并发推进的新水位。
- **分批限速与多实例互斥**：每批最多删 `batch_size` 行，单轮最多跑 `max_batches_per_round` 批，批间停顿 `batch_interval` 用于消化首次大积压；多实例通过数据库互斥锁（MySQL/TiDB `GET_LOCK`、PostgreSQL `pg_try_advisory_lock` 与本机锁）保证同一时刻只有一个实例执行清理，停机时立即中止并在下次启动后断点续删。
