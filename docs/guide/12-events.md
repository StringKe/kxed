# 事件

下单后发布一次 `OrderPlaced`，让实时看板收到订单，再让每个实例更新自己的计数。用同一笔订单区分事件发布、订阅执行和客户端收件。

## 发布订单并订阅事件

新建 `Cargo.toml`。

```toml
[package]
name = "guide-events"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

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

`#[event]`、`#[on]` 与 `#[mutation]` 在编译期自动注册，启动入口不用逐个登记。

新建 `src/main.rs`，注入计数器并挂载 `/ws` 实时看板入口。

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

这里的订单号来自进程内计数器，重启后会从头分配，多实例也可能产生相同号码。真实订单应由业务存储生成唯一标识。示例允许匿名下单，所有看板连接都能加入同一频道。上线前要[核对身份](07-auth.md)，并在加入频道前检查订单可见范围。

## 验证

运行 `cargo run`，另开终端提交一笔订单。响应可能先于两个订阅函数返回，所以稍后再读取 `/metrics`。

```bash exec
curl --fail --silent -H 'content-type: application/json' \
  -d '{"item":"tea","qty":2}' \
  http://127.0.0.1:8080/_rpc/orders.place; echo
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^order_events_' | sort
```

新启动的单实例首次收到有效订单时，应返回订单号 1，两个计数各加 1。

```text output
{"order_id":1}
order_events_fanned_out_total 1
order_events_seen_total 1
```

`order_events_fanned_out_total` 在调用 `broadcast` 之前增加，即使看板没有连接也能看到它。要确认客户端确实收到数据，先在另一终端用 `websocat ws://127.0.0.1:8080/ws` 连上看板，再提交订单。首笔订单的帧如下，后续请求要和各自返回的订单号核对。连接方法见 [WebSocket](24-websocket.md#用-websocat-发帧)。

```text
{"kind":"OrderPlaced","body":{"order_id":1,"buyer":"guest","item":"tea","qty":2},"topic":"orders.feed"}
```

把 `qty` 改为 0 再提交，应收到 422。输入校验发生在分配订单号之前，两个计数都应保持原值，看板也不应多出订单。恢复到 1 至 99 再试。

## 三种订阅

同一个事件可以挂多个订阅函数。先判断要在哪些实例执行，再决定订阅失败后能否容忍遗漏。需要按历史变更对账或跨应用传递时，参见[领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md)。

| 订阅写法 | 在哪里执行 | 适用场景 |
| --- | --- | --- |
| `#[on(OrderPlaced)]` | 只在调用 `emit` 的那个实例跑一次 | 调 `broadcast` 推消息（广播自带跨实例分发，调一次就够） |
| `#[on(OrderPlaced, every_process)]` | 集群里每个在线实例各跑一次 | 清理各实例本地内存缓存、更新本机指标 |
| `#[on(OrderPlaced, durable)]` | 先写入持久化任务队列，由工作实例至少执行一次 | 发邮件、调外部 Webhook 等不能丢的副作用 |

`ctx.emit(event).await?` 等到接纳结果。像本例这样没有持久订阅时，只要一个本机或远端订阅者接纳，发布就可能成功。订阅不继承请求身份，把需要的用户 ID 显式放进事件。

## 订阅里能做什么

默认和 `durable` 订阅可继续提交任务或发布事件。在 `every_process` 中这样做会收到 `task_origin_forbidden`。直接写数据库或调用 `broadcast` 仍可执行，但每个收到事件的实例都会做一次。这就是看板广播使用默认订阅的原因。

## emit、push 与 broadcast

三个方法均接收 `#[event]` 结构体，按接收对象选用：

| 方法 | 发给谁 | 返回值 |
| --- | --- | --- |
| `ctx.emit(event)` | 服务端的 `#[on]` 订阅函数，不直接发给客户端连接 | `Result<(), EmitError>` |
| `ctx.push(uid, event)` | 该用户 `uid` 绑定的全部在线 WebSocket 连接 | `Result<bool, PushError>`，对方离线时返回 `Ok(false)` |
| `ctx.broadcast(topic, event)` | 加入了该 `topic` 的全部在线 WebSocket 连接 | `Result<(), BroadcastError>` |

## durable 订阅与业务事务同提交

发回执等操作使用 `durable` 订阅。发布时传稳定的 `.key(..)`，投递时用 `ctx.delivery_key()` 去重。直接发布时，键只对持久订阅记录生效。重复发布同一事件仍可能再次更新计数或向看板广播。

直接发布给多个持久订阅者时，内置 SQL 和 Redis 存储按批接纳各订阅记录。自定义存储如果不支持整批接纳，会改为逐条并发提交。收到 `PartiallyAdmitted` 时，已接纳的记录仍会执行。重发要沿用原来的键，接收方也应按业务标识去重。

### 与业务写入同提交

快速示例没有启用 SQL 事务发布。接入业务数据库时，先为主包选择匹配的驱动。例如 SQLite 同时开启 `seaorm-sqlite` 和 `task-sqlite`。内存 SQLite 的不同连接池各有自己的库，联调时用同一个临时文件。

任务存储必须与业务事务使用同一个 SQL 库。本例只声明了两个普通订阅者，单独配置 `database.url` 不会打开完整任务存储。可以显式把 `tasks.storage.url` 指向同一个业务库。若另外声明了 Task 或 `#[on(E, durable)]`，也可按[存储选择规则](../../crates/runtime/docs/TASK-STORAGE.md)复用业务库。

用 `begin_write` 开启事务，在事务中保存订单，再调用 `ctx.emit(event).within(&txn).await?`。只有提交后才会派发，回滚时订单与事件一起撤销。验证时各做一次提交和回滚，回滚那笔不应产生回执。可运行代码见[下单示例](../../examples/task-queues/src/orders.rs)。

## 测试

开启 `testing` 后，`TestApp` 能记录进程内发布的事件。下面的测试只断言一笔订单发布一次 `OrderPlaced`。它没有挂载 `/ws`，客户端收件仍要用前面的看板连接验证。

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
| 找不到 `.within(&txn)` 方法 | 编译时没有启用 SQL 任务存储 | 为所用数据库开启对应的任务驱动，例如 `task-sqlite` |
| 直接发布时返回 `event_durable_storage_required` | 已声明持久订阅，但没有可用的持久任务存储 | 检查程序启用的任务驱动与生效的 `tasks.storage.url` |
| `emit(..).within(&txn)` 报 `event_transaction_unsupported` | 运行中的任务存储不支持 SQL 事务，例如纯内存或 Redis | 选择支持业务事务的 SQL 任务存储 |
| 返回 `task_transaction_database_mismatch` | 任务存储与业务事务连接到不同的数据库或 schema | 核对 `tasks.storage.url` 与 `database.url`。使用 SQLite 时确认两端指向同一个文件 |

继续阅读 [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递)、[mailer 示例](../../examples/mailer/README.md)、[多实例集群](16-cluster.md)。
