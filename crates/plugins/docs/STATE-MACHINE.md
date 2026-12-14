# 业务状态机

用订单支付验证状态流转。第一次付款应把 `draft` 改成 `paid`，同一请求重试应复用结果。可运行示例见[状态机教程](../../../docs/guide/26-state-machine.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["state-machine", "seaorm-sqlite"] }
```

示例使用 SQLite。设置 `database.url` 后，先注册 `SeaOrmPlugin::new()`，再注册 `StateMachinePlugin::new()`。只做单机测试时可省略数据库，使用默认内存存储。

```toml
[state_machine]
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

同一笔付款重试时沿用 `payment_id`，检查 `outcome.idempotent_replay`。新付款使用新键，状态已是 `paid` 时重复付款会因没有可用的流转规则而失败。

## 存储适配器（Adapter 模式）

按数据是否需要跨进程共享选择后端。要直接读写业务表字段，实现 `StateMachineStore` 并传给 `StateMachinePlugin::adapter(custom)`。

| `state_machine.backend` | 存储实现 | 所需特性与前置插件 |
| --- | --- | --- |
| `memory`（默认） | `MemoryStateMachineStore` | `state-machine`。进程重启丢失记录，集群默认拒绝启动 |
| `database` | `SqlStateMachineStore` | `state-machine` 和对应 `seaorm-*` 驱动。注册 `SeaOrmPlugin` 并设置 `database.url` |
| `redis` | `RedisStateMachineStore` | `state-machine-redis` 或 `cluster-backends`。注册 `RedisPlugin` 并设置 `redis.url` |

## 外部 SQL 事务协同

1. 用 SeaORM 开启业务事务 `tx`，在事务中更新业务表。
2. 调用 `BoundMachine::fire_in_tx(&tx, ...)`，保留返回的 `PendingTxTransition`。状态与审计日志会写入同一事务。
3. `tx.commit().await?` 成功后执行 `pending.run_hooks().await?`。回滚时跳过回调。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `state_machine.backend` | `memory` | 仅用于 `StateMachinePlugin::new()`，自定义适配器忽略此项 |
| `state_machine.backend_timeout` | `5s` | 单次存储操作超时，范围 `1ms..=5m` |
| `state_machine.max_history_per_entity` | `256` | 内存与 Redis 后端单实体最大历史条数，范围 `1..=10000` |
| `state_machine.redis_key_prefix` | `kxed:sm` | Redis 键前缀，`1..=128` 字节且不含空白字符 |
