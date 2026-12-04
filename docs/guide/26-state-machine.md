# 持久化状态机

本篇用 `StateMachinePlugin` 为订单实现 `draft -> paid` 持久化状态流转，并验证幂等重放与非法状态拦截。

## 编写状态机接口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)。

第 1 步，新建 `Cargo.toml`，启用 `state-machine` 特性：

```toml
[package]
name = "guide-state-machine"
version = "0.0.15-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.15-alpha", features = ["state-machine"] }
```

第 2 步，定义订单状态与事件并挂载支付接口，写 `src/main.rs`：

```rust
use kxed::plugins::state_machine::{
    EventKey, FireOptions, MachineDefinition, StateKey, StateMachinePlugin,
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

fn order_definition() -> Result<MachineDefinition<OrderState, OrderEvent, ()>, AppErr> {
    MachineDefinition::builder("order", OrderState::Draft)
        .transition(OrderState::Draft, OrderEvent::Pay, OrderState::Paid)
        .build()
        .map_err(Into::into)
}

async fn pay_order(
    ctx: AppCtx,
    Path((order_id, key)): Path<(String, String)>,
) -> Result<String, AppErr> {
    let sm = ctx.state_machine()?.bind(order_definition()?);
    sm.create_if_absent(&order_id, ()).await?;
    let outcome = sm
        .fire(&order_id, OrderEvent::Pay, FireOptions::new().with_key(key))
        .await?;
    Ok(format!("{} replayed={}\n", outcome.to.as_str(), outcome.idempotent_replay))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(StateMachinePlugin::new())
        .routes(|router| {
            router.route("/orders/{id}/pay/{key}", post(pay_order));
        })
        .run()
        .await
}
```

- `StateMachinePlugin::new()` 默认使用内存适配器，适合本地开发与自动化测试。
- 传入相同幂等键 `FireOptions::new().with_key(key)` 时，状态机直接返回已记录的流转结果并标记 `replayed=true`。

## 验证

启动服务：

```bash run
cargo run
```

依次发起首次支付、携带相同幂等键重放，以及使用新幂等键重复支付（预期被状态转移表拒绝返回 `409`）：

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/orders/ord-1/pay/k1
curl --fail --silent -X POST http://127.0.0.1:8080/orders/ord-1/pay/k1
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/orders/ord-1/pay/k2
```

预期输出：

```text output
paid replayed=false
paid replayed=true
409
```

## 切换持久化后端与多实例部署

> [!WARNING]
> 多实例集群下默认的 `state_machine.backend = "memory"` 会被启动门禁直接拦截（各实例内存状态互不相通）。上线多实例前必须切换到关系数据库或 Redis 共享后端。

在配置中切换存储适配器即可，上面的 `pay_order` 业务代码无需改动：

- **关系数据库（`state_machine.backend = "database"`）**：开启 `seaorm-postgres` / `seaorm-mysql` / `seaorm-sqlite` 并注册 `SeaOrmPlugin`，可使用 `BoundMachine::fire_in_tx(&tx, ...)` 与业务表更新在同一个 SQL 事务里提交，提交后再调用 `PendingTxTransition::run_hooks().await?`。
- **Redis（`state_machine.backend = "redis"`）**：开启 `cluster-backends`（或单独开 `state-machine-redis`），注册 `RedisPlugin::new()` 并配置共享 `redis.url` 与 `state_machine.backend = "redis"`，适合高并发跨实例状态流转。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 多实例集群启动拦截提示 `state_machine` 为本地存储 | 开启组网后 `state_machine.backend` 仍为默认的 `"memory"` | 切为 `"database"` 并注册 `SeaOrmPlugin`，或开启 `cluster-backends` 配好 `redis.url` 与 `"redis"` 后端 |
| 重复调用 `fire` 返回 `409` 而不是幂等重放 | 两次调用传入了不同的幂等键，或当前状态没有对应事件的合法转移边 | 客户端重试同一动作须复用相同 `with_key(key)`；确认当前状态允许该事件 |
| 设了 `backend = "redis"` 但启动报错缺插件 | 未启用 `state-machine-redis` / `cluster-backends` 或未注册 `RedisPlugin` | 在 `Cargo.toml` 启用 `cluster-backends`，注册 `RedisPlugin::new()` 并配置 `redis.url` |

## 参考

- [持久化状态机插件参考](../../crates/plugins/docs/STATE-MACHINE.md)：守卫、后置回调、转移历史审计与全部配置键说明
- [关系数据库](05-database.md)：接入 SeaORM 连接池与事务协同
- [多实例集群](16-cluster.md)：Fabric 多实例、`StateMachinePlugin` 与 `ConsensusPlugin` 选型对照
