# 事件

下单后发布 `OrderPlaced`，分别向在线客户端广播，并更新每个实例的计数。

## 发布订单并订阅事件

新建 `Cargo.toml`。

```toml
[package]
name = "guide-events"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/orders.rs`，用进程内原子计数生成演示订单号，通过 `orders.place` 发布 `OrderPlaced` 事件，再挂载默认订阅者与 `every_process` 订阅者。

```rust
use kxed::net::Ws;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct OrderSeq(AtomicU64);

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct PlaceOrder {
    #[garde(length(chars, min = 1, max = 64))]
    pub(crate) item: String,
    #[garde(range(min = 1, max = 99))]
    pub(crate) qty: u32,
}

#[event]
pub(crate) struct OrderPlaced {
    pub(crate) order_id: u64,
    pub(crate) buyer: String,
    pub(crate) item: String,
    pub(crate) qty: u32,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Placed {
    pub(crate) order_id: u64,
}

/// 生成订单号后发布领域事件；主接口不必等待订阅函数跑完。
#[mutation(name = "orders.place", public)]
pub(crate) async fn place_order(ctx: &AppCtx, input: PlaceOrder) -> Result<Placed, AppErr> {
    let order_id = ctx.require_state::<OrderSeq>()?.0.fetch_add(1, Ordering::Relaxed) + 1;
    let buyer = ctx
        .identity()
        .map_or_else(|| "guest".to_owned(), |who| who.subject().to_owned());
    ctx.emit(OrderPlaced { order_id, buyer, item: input.item, qty: input.qty }).await?;
    Ok(Placed { order_id })
}

/// 实时看板连接加入 `orders.feed` 频道接收订单广播。
pub(crate) async fn feed(mut socket: Ws) -> Result<(), AppErr> {
    socket.join("orders.feed")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

/// 默认订阅：只在发布事件的那个实例跑一次（广播本身会自动跨实例扇出）。
#[on(OrderPlaced)]
async fn fan_out(ctx: &AppCtx, event: OrderPlaced) {
    kxed::metrics::counter!("order_events_fanned_out_total").increment(1);
    if let Err(error) = ctx.broadcast("orders.feed", event).await {
        kxed::tracing::warn!(%error, "order feed broadcast had no active targets");
    }
}

/// 每实例订阅：集群内每个在线实例都会跑一次，适合更新本机指标或清理本地缓存。
#[on(OrderPlaced, every_process)]
async fn count_seen(_event: OrderPlaced) {
    kxed::metrics::counter!("order_events_seen_total").increment(1);
}
```

新建 `src/main.rs`，注入计数器并挂载 `/ws` 实时看板入口（`#[event]`、`#[on]` 与 `#[mutation]` 在编译期自动注册）。

```rust
mod orders;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(orders::OrderSeq::default())
        .ws("/ws", orders::feed)
        .run()
        .await
}
```

接口为本地验证开放匿名访问。上线前要核对下单身份，见[认证](07-auth.md)。

## 验证

启动 `cargo run`，另开终端发送一笔下单请求并等待异步订阅函数更新 `/metrics` 指标：

```bash exec
curl --fail --silent -H 'content-type: application/json' \
  -d '{"item":"tea","qty":2}' \
  http://127.0.0.1:8080/_rpc/orders.place; echo
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^order_events_' | sort
```

预期输出如下。

```text output
{"order_id":1}
order_events_fanned_out_total 1
order_events_seen_total 1
```

如果提前在另一终端用 `websocat ws://127.0.0.1:8080/ws` 连上看板（用法见 [WebSocket](24-websocket.md#用-websocat-发帧)），下单同时还会收到推送帧：

```text
{"kind":"OrderPlaced","body":{"order_id":1,"buyer":"guest","item":"tea","qty":2},"topic":"orders.feed"}
```

## 三种订阅

同一个事件可以挂多个订阅函数，按执行范围与可靠性选择对应模式：

| 订阅写法 | 在哪里执行 | 适用场景 |
| --- | --- | --- |
| `#[on(OrderPlaced)]` | 只在调用 `emit` 的那个实例跑一次 | 调 `broadcast` 推消息（广播自带跨实例分发，调一次就够） |
| `#[on(OrderPlaced, every_process)]` | 集群里每个在线实例各跑一次 | 清理各实例本地内存缓存、更新本机指标 |
| `#[on(OrderPlaced, durable)]` | 先写入持久化任务队列，由工作实例至少执行一次 | 发邮件、调外部 Webhook 等不能丢的副作用 |

发布要执行 `ctx.emit(event).await?`。订阅不继承请求身份，把所需用户 ID 显式放进事件字段。

## 订阅里能做什么

默认和 `durable` 订阅可继续提交任务或发布事件。
`every_process` 只能刷新本地状态，提交任务或再次发事件会报 `task_origin_forbidden`。

## emit、push 与 broadcast

三个方法均接收 `#[event]` 结构体，按接收对象选用：

| 方法 | 发给谁 | 返回值 |
| --- | --- | --- |
| `ctx.emit(event)` | 服务端的 `#[on]` 订阅函数，不直接发给客户端连接 | `Result<(), EmitError>` |
| `ctx.push(uid, event)` | 该用户 `uid` 绑定的全部在线 WebSocket 连接 | `Result<bool, PushError>`，对方离线时返回 `Ok(false)` |
| `ctx.broadcast(topic, event)` | 加入了该 `topic` 的全部在线 WebSocket 连接 | `Result<(), BroadcastError>` |

## durable 订阅与业务事务同提交

发回执等操作使用 `durable` 订阅。发布时传 `.key(..)`，投递时用 `ctx.delivery_key()` 去重。

### 与业务写入同提交

在同一个 SQL 库中用 `begin_write` 开启事务，再用 `ctx.emit(event).within(&txn).await?` 写入事件。事务提交后才派发。可运行代码见[下单示例](../../examples/task-queues/src/orders.rs)。

## 测试

开启 `testing` 特性后，`TestApp` 会记录成功发布的事件与广播，无需连接 WebSocket 即可断言。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["testing"] }
```

新建 `src/tests.rs`。

```rust
use crate::orders::{OrderPlaced, OrderSeq};
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn placing_an_order_emits_order_placed() {
    let app = App::new().provide(OrderSeq::default());
    let app = TestApp::start(app).await.unwrap();
    let placed = app
        .call("orders.place", kxed::serde_json::json!({ "item": "tea", "qty": 2 }))
        .await
        .unwrap();
    assert_eq!(placed["order_id"], 1);
    app.wait_until("OrderPlaced is emitted", |app| !app.emitted::<OrderPlaced>().is_empty()).await;
    assert_eq!(app.emitted::<OrderPlaced>().len(), 1);
    app.shutdown().await.unwrap();
}
```

运行 `cargo test` 前，`src/main.rs` 的完整内容是：

```rust
mod orders;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(orders::OrderSeq::default())
        .ws("/ws", orders::feed)
        .run()
        .await
}
```

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 调了 `ctx.emit(event)` 但订阅者没触发 | 忘了加 `.await?`，或写在了回滚逻辑之前 | 补上 `.await?`；需随写库同成同败时改用 `ctx.emit(e).within(&txn).await?` |
| 订阅函数内返回 `500` `task_origin_forbidden` | 在 `#[on(E, every_process)]` 里调用了 `ctx.submit` 或 `ctx.emit` | 去掉 `every_process`（只在发布实例跑一次）或改用 `durable` 订阅 |
| `#[on(..)]` 编译提示首参类型错误 | 把事件放到了 `ctx` 前面，或 `ctx` 漏写 `&` | 统一写成 `async fn handle(ctx: &AppCtx, event: E)`（`durable` 可用 `&TaskCtx`） |
| `emit(..).within(&txn)` 报 `event_transaction_unsupported` | 任务存储是内存 / Redis，或与业务事务不在同一个 SQL 库 | 让 `tasks.storage.url` 共用主 SQL `database.url` |

继续阅读 [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递)、[mailer 示例](../../examples/mailer/README.md)、[多实例集群](16-cluster.md)。
