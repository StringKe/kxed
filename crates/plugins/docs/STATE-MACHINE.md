# 业务状态机

用订单支付验证状态流转。第一次付款应把 `draft` 改成 `paid`，同一请求重试应复用结果。可运行示例见[状态机教程](../../../docs/guide/26-state-machine.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["state-machine", "seaorm-sqlite"] }
```

示例使用 SQLite。设置 `database.url` 后，先注册 `SeaOrmPlugin::new()`，再注册 `StateMachinePlugin::new()`。只做单机测试时可省略数据库，使用默认内存存储。

```toml
# config/state_machine.toml
backend = "database"
backend_timeout = "5s"
max_history_per_entity = 256
```

用 `StateKey` 和 `EventKey` 定义持久化名称。下例只允许草稿订单执行付款。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::state_machine::{
    EventKey, FireOptions, MachineDefinition, StateKey,
};
use kxed::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum OrderState {
    Draft,
    Paid,
}

impl StateKey for OrderState {
    fn as_str(&self) -> &str {
        match self {
            Self::Draft => "draft",
            Self::Paid => "paid",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "draft" => Some(Self::Draft),
            "paid" => Some(Self::Paid),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum OrderEvent {
    Pay,
}

impl EventKey for OrderEvent {
    fn as_str(&self) -> &str {
        match self {
            Self::Pay => "pay",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "pay" => Some(Self::Pay),
            _ => None,
        }
    }
}

async fn pay_order(ctx: &AppCtx, order_id: &str, payment_id: &str) -> Result<String, AppErr> {
    let def = MachineDefinition::<OrderState, OrderEvent, ()>::builder("order", OrderState::Draft)
        .transition(OrderState::Draft, OrderEvent::Pay, OrderState::Paid)
        .build()?;
    let sm = ctx.state_machine()?.bind(def);
    sm.create_if_absent(order_id, ()).await?;
    let outcome = sm
        .fire(order_id, OrderEvent::Pay, FireOptions::new().with_key(payment_id))
        .await?;
    Ok(outcome.to.as_str().to_owned())
}
```

这里的 `Pay` 只推进订单状态。实际收款由应用完成。服务端应先核实支付结果，再用真实交易标识触发流转。

## 事件、并发与幂等

`MachineDefinition` 的状态和事件名会写入存储。部署新版本时保留已持久化名称的解析逻辑。用 `definition().to_mermaid()` 查看状态图，`allowed_events` 和 `can_transition` 查询定义中存在的路径。执行时还会检查同步或异步条件，分别通过 `guarded_transition` 和 `async_guarded_transition` 注册。

| 操作或结果 | 如何处理 |
| --- | --- |
| 首次处理交易 | 用 `with_key(payment_id)` 绑定本次业务动作。可通过 `with_actor` 和 `with_metadata` 保存操作人与审计信息，`with_next_data` 更新状态机数据 |
| 同一实体、同一事件和相同键 | 返回原转移结果，`outcome.idempotent_replay` 为真，不重复执行提交后回调 |
| 同一实体把同一个键用于不同事件 | 返回 409 `IdempotencyConflict`。检查调用方的键分配，避免给不同业务动作复用同一交易标识 |
| 目标状态不支持该事件 | 返回 409 `InvalidTransition`。例如新键重复支付已付款订单。先用 `load` 确认当前状态 |
| 操作要求指定版本 | 用 `with_expected_version(version)`。版本过期或并发写入冲突时返回 409 `VersionConflict`。重读后再判断操作是否仍适用 |
| 守卫拒绝 | 返回 422 `GuardRejected`，先修正业务条件 |

用 `history(order_id, 50, None)` 查看最近的转移记录，下页传入上一页最小版本号作为 `before_version`。行为边界见[幂等与版本测试](../src/state_machine/tests/invariants.rs)。

## 存储适配器（Adapter 模式）

使用内置后端时由 `StateMachinePlugin::new()` 读取配置。要直接读写业务表字段，实现 `StateMachineStore`，改用 `StateMachinePlugin::adapter(custom)`。**使用自定义适配器时必须移除显式的 `state_machine.backend`**，否则[启动预检](../src/state_machine/plugin.rs)会拒绝配置。

| `backend` 取值 | 存储 | 启用条件 |
| --- | --- | --- |
| `memory`（默认） | `MemoryStateMachineStore` | `state-machine`。进程重启丢失记录，集群默认拒绝启动 |
| `database` | `SqlStateMachineStore` | `state-machine` 和对应 `seaorm-*` 驱动。注册 `SeaOrmPlugin` 并设置 `database.url` |
| `redis` | `RedisStateMachineStore` | `state-machine-redis` 或 `cluster-backends`。注册 `RedisPlugin` 并设置 `redis.url` |

SQL 后端启动时按当前表名执行迁移，默认使用 `kxed_sm_instances` 和 `kxed_sm_transitions`。多应用共用数据库时，可以用 `with_table_prefix` 或 `with_tables` 分开表名。重复或非法表名会在启动时被拒绝。

## 外部 SQL 事务协同

1. 用 SeaORM 开启业务事务 `tx`，在事务中更新业务表。
2. 调用 `BoundMachine::fire_in_tx(&tx, ...)`，保留返回的 `PendingTxTransition`。状态与审计日志会写入同一事务。
3. `tx.commit().await?` 成功后执行 `pending.run_hooks().await?`。回滚则丢弃 `pending`，跳过回调。

需要在同一事务创建或读取实例时，使用 `create_in_tx`、`load_in_tx`。以下片段复用示例里的 `sm`，假设实例已经创建。

<!-- 不编译：应用侧已创建订单状态实例，业务写入与错误映射由应用提供 -->
```rust,ignore
let db = ctx.db()?;
let tx = kxed::plugins::seaorm::begin_transaction(&db).await?;
let pending = sm.fire_in_tx(
    &tx,
    order_id,
    OrderEvent::Pay,
    FireOptions::new().with_key(payment_id),
).await?;
tx.commit().await?;
let outcome = pending.run_hooks().await?;
```

`on_after_transition` 在状态落库后执行。若返回 `HookFailed`，先查状态和历史，再补偿失败的回调。已提交的流转不会自动撤销。需要跨进程重试的通知可在同一业务事务内[登记通知](NOTIFY.md#快速接入)。提交和回滚示例见 [SQL 事务测试](../src/state_machine/tests/sql_tx.rs)。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `state_machine.backend` | `memory` | 仅用于 `StateMachinePlugin::new()`，自定义适配器不得显式配置 |
| `state_machine.backend_timeout` | `5s` | 单次存储操作超时，范围 `1ms..=5m` |
| `state_machine.max_history_per_entity` | `256` | 内存与 Redis 后端单实体最大历史条数，范围 `1..=10000` |
| `state_machine.redis_key_prefix` | `kxed:sm` | Redis 键前缀，`1..=128` 字节且不含空白字符 |
