# 持久化状态机

在内存中把订单从 `draft` 改为 `paid`，用三次请求区分首次支付、重试和重复支付。需要跨进程保留订单状态时再换用共享存储。

## 编写状态机接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-state-machine"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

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

这里的「支付」只改变订单状态，示例没有调用支付渠道。`order` 是状态机名，`ord-1` 是订单号，`k1` 用于标识一次付款。`create_if_absent` 只在第一次遇到该订单时写入 `draft`。后续请求从已有状态继续。

状态和事件按 `as_str` 返回的名称保存。切换持久化存储后，修改 Rust 枚举时仍要让 `from_str` 能读懂存量记录。

## 验证

用新进程启动服务，内存里还没有订单。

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

| 请求 | 状态机做了什么 | 如何判断 |
| --- | --- | --- |
| 第一次用 `k1` | 在 `draft` 上执行 `Pay`，进入 `paid` | `replayed=false` 表示发生了一次新转移 |
| 再次用 `k1` | 找到同一订单、同一事件的处理记录，返回当时的结果 | `replayed=true`，未再支付一次 |
| 改用 `k2` | 按新操作检查当前状态，`paid` 没有通往下一步的 `Pay` 转移 | 返回 409，订单仍为 `paid` |

最后一条命令丢弃响应体，只显示状态码。需要区分冲突时，去掉 `--output` 和 `--write-out` 查看错误详情。这里触发的是 `InvalidTransition`。在更复杂的定义中，同一键指向不同事件或提交了过期版本也会返回 409，处理方式见[并发与幂等](../../crates/plugins/docs/STATE-MACHINE.md#事件并发与幂等)。

如果第一行就显示 `replayed=true`，说明当前进程已处理过这笔付款。换一个未用过的订单号重新跑三次，或重启默认内存后端。

## 切换持久化后端与多实例部署

内存后端随进程退出丢失状态和幂等记录。切换到共享存储时，先为应用注册存储插件，再注册 `StateMachinePlugin`。

| 存储 | 主包特性与插件 | 连接和状态配置 |
| --- | --- | --- |
| 数据库 | 保留 `state-machine`，再启用对应的 `seaorm-*` 驱动并注册 `SeaOrmPlugin` | 在 `database.toml` 中填写 `url`，在 `state_machine.toml` 中设置 `backend = "database"` |
| Redis | 启用 `state-machine-redis` 并注册 `RedisPlugin` | 在 `redis.toml` 中填写 `url`，在 `state_machine.toml` 中设置 `backend = "redis"` |

验证共享存储时，让一个实例处理第一次 `k1`，另一个实例接收第二次 `k1`。后者应返回 `replayed=true`。若再次发生新转移，先确认两个实例使用相同的状态机名、存储位置和键前缀。

真实付款要把键绑定到同一笔渠道交易，重试复用原键。状态机只能判断本地转移是否已处理。渠道超时时，先核对渠道交易结果，再决定如何更新订单。业务表与状态机需要一起提交时，可用 [`fire_in_tx`](../../crates/plugins/docs/STATE-MACHINE.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 多实例集群启动拦截提示 `state_machine` 为本地存储 | 开启组网后 `state_machine.backend` 仍为默认的 `"memory"` | 切为 `"database"` 并注册 `SeaOrmPlugin`，或开启 `cluster-backends` 配好 `redis.url` 与 `"redis"` 后端 |
| 多个请求同时操作一个订单，发生版本冲突 | 提交时订单已被另一请求更新 | 重新读取状态和版本，再决定是否仍应发起该事件 |
| 重试时返回原来的目标状态，但订单后来又变化了 | 重放返回当次转移的结果 | 用 `load` 查询订单当前状态，结合 `history` 核对后续事件 |

继续阅读 [持久化状态机插件参考](../../crates/plugins/docs/STATE-MACHINE.md)、[关系数据库](05-database.md)、[多实例集群](16-cluster.md)。
