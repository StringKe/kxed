# 持久化状态机

让订单从 `draft` 进入 `paid`。分别用相同和不同的幂等键重复付款，比较响应。

## 编写状态机接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-state-machine"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["state-machine"] }
```

新建 `src/main.rs`，定义订单状态与事件并挂载支付接口。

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

默认状态保存在内存中。重新启动会清空演示数据。

## 验证

启动服务：

```bash run
cargo run
```

另开终端支付一次，重放同一请求，再换键重复支付。

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/orders/ord-1/pay/k1
curl --fail --silent -X POST http://127.0.0.1:8080/orders/ord-1/pay/k1
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/orders/ord-1/pay/k2
```

预期输出如下。

```text output
paid replayed=false
paid replayed=true
409
```

## 切换持久化后端与多实例部署

多实例需要共享状态。使用数据库时先注册 `SeaOrmPlugin`，使用 Redis 时先注册 `RedisPlugin`，再按[状态机配置](../../crates/plugins/docs/STATE-MACHINE.md)选择后端。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 多实例集群启动拦截提示 `state_machine` 为本地存储 | 开启组网后 `state_machine.backend` 仍为默认的 `"memory"` | 切为 `"database"` 并注册 `SeaOrmPlugin`，或开启 `cluster-backends` 配好 `redis.url` 与 `"redis"` 后端 |
| 重复调用 `fire` 返回 `409` 而不是幂等重放 | 两次调用传入了不同的幂等键，或当前状态没有对应事件的合法转移边 | 客户端重试同一动作须复用相同 `with_key(key)`；确认当前状态允许该事件 |
| 设了 `backend = "redis"` 但启动报错缺插件 | 未启用 `state-machine-redis` / `cluster-backends` 或未注册 `RedisPlugin` | 在 `Cargo.toml` 启用 `cluster-backends`，注册 `RedisPlugin::new()` 并配置 `redis.url` |

继续阅读 [持久化状态机插件参考](../../crates/plugins/docs/STATE-MACHINE.md)、[关系数据库](05-database.md)、[多实例集群](16-cluster.md)。
