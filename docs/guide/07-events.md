# Event 订阅

本篇把 WebSocket 消息先写进房间 Resident 取得序号，再作为 Event 发布，由两个订阅者分别广播和计数。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-events"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/rooms.rs`，房间只在内存里计数，落盘与重建的写法见 [Resident 的落盘与重建](06-residents.md#落盘与重建)：

```rust
use kxed::prelude::*;

pub(crate) struct ChatRoom {
    posts: u64,
}

/// 写入一条消息，reply 是写入后的消息数。
#[derive(Deserialize, Serialize)]
pub(crate) struct Say;

#[resident(name = "chat.room")]
impl Resident for ChatRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(ChatRoom { posts: 0 })
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, _: Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.posts += 1;
        Ok(self.posts)
    }
}
```

新建 `src/ws.rs`：

```rust
use crate::rooms::{ChatRoom, Say};
use kxed::prelude::*;

#[derive(Deserialize)]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
struct Incoming {
    text: String,
}

#[event]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
    seq: u64,
}

/// 第一帧是 join，之后每一帧是一条消息。
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    socket.bind(join.user.clone())?;
    socket.join(&format!("room:{}", join.room))?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let seq = socket.resident::<ChatRoom>(join.room.clone()).call(Say).await?;
        socket.emit(ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
            seq,
        })
        .await?;
    }
    Ok(())
}

#[on(ChatPosted)]
async fn fan_out(ctx: &AppCtx, event: ChatPosted) {
    kxed::metrics::counter!("chat_posts_fanned_out_total").increment(1);
    let topic = format!("room:{}", event.room);
    if let Err(error) = ctx.broadcast(&topic, event).await {
        kxed::tracing::warn!(%error, %topic, "room broadcast was rejected by every target");
    }
}

#[on(ChatPosted, every_process)]
async fn count(_event: ChatPosted) {
    kxed::metrics::counter!("chat_posts_seen_total").increment(1);
}
```

`src/main.rs`：

```rust
mod rooms;
mod ws;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

`#[event]` 与 `#[on]` 声明即登记，`App` 上不需要注册。`kxed::metrics::counter!` 记下的计数自动出现在 `/metrics`，不用自己拼 Prometheus 文本。

本篇为了演示让客户端在第一帧自报 `user`，任何客户端都能借此冒领别人的 uid、收到发给他的 `push`，并以他的名字发言。真实应用只从认证身份取 uid：`socket.bind(socket.require_identity().await?.uid())?`，uid 带 guard，撤销凭据时框架能按它断开连接；`ChatPosted` 的 `user` 同样取这个身份，不取客户端发来的字段。认证写法见 [认证教程](13-auth.md)，完整做法见 [full-backend 示例的安全边界](../../examples/full-backend/README.md#安全边界)。

## 验证

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

预期收到两行，`seq` 是房间写入后的消息数：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello","seq":1},"topic":"room:lobby"}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts' | sort
```

预期输出，单进程时两个订阅者各执行一次：

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## 三种订阅

| 订阅 | 执行位置 | 本例用途 |
|---|---|---|
| `#[on(ChatPosted)]` | 只在 emit 所在进程执行一次 | 广播到 topic；广播自己会扇出到其他进程上的连接，所以只做一次 |
| `#[on(ChatPosted, every_process)]` | 每个进程各执行一次 | 各进程自己的计数或缓存失效 |
| `#[on(ChatPosted, durable)]` | 经持久 Task 至少执行一次 | 本例不用，见下文 |

发布只有 `ctx.emit(event).await` 一种写法，它按订阅声明投递三种订阅：以后在别的模块给这个事件加 durable 订阅者，发布写法不用改，发布结果的变化见 [durable 订阅](#durable-订阅)。`ctx.emit(e)` 不 `.await` 就不发布，`let _ = ctx.emit(e);` 会被 clippy 的 `let_underscore_future` 指出，运行时也写一条 warn。

订阅函数是 `async fn`，参数是事件本身，或者 `(ctx: &AppCtx, event)`；durable 订阅的首参也可以写 `ctx: &TaskCtx`。返回 `()` 或 `Result<(), E>`，`Err` 记为一次失败的投递。订阅里的 `ctx` 不带发布方的请求，`ctx.identity()` 总是 `None`，[`require_role` 与 `require_permission`](13-auth.md#角色与权限) 总是返回 401；需要发布方身份时把用户 id 写进 Event 字段。

`emit` 不等订阅者执行完。所有可接纳的一方都满载时返回 `EmitError::Emit(Reject::Busy)`（`error.reject()` 取出 `Reject`），经 `?` 成为带 `Retry-After` 的 503；事件有 `durable` 订阅者且持久记录已接纳时，普通订阅者被拒不报错；没有任何订阅者时同样返回 `Ok`。HTTP handler 在业务写入之后才 emit 时写 `.await.after_side_effect()?`，免得客户端按 503 重发，见 [返回错误](02-http.md#返回错误)。必须执行的订阅声明为 `durable`。合同见 [SPEC 第 7.9 节](../SPEC.md#79-event)。

Event 的名字同时是跨进程声明名和 WebSocket 信封里的 `kind`，本例没写，所以 `kind` 是 `ChatPosted`；要固定时写 `#[event(name = "chat.posted")]`。给已上线的 Event 加字段时写 `#[serde(default)]`，规则见 [SPEC 的载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)。Event、Task、Resident 消息里的二进制字段写 `Bytes`（prelude 已导出），不写 `Vec<u8>`：普通 `Vec<u8>` 按整数数组编码，体积约翻倍。

## 订阅里能做什么

`every_process` 订阅里只做本进程内的事，例如清本机缓存。缺省订阅和 durable 订阅里可以提交 Task、登记 Cron、调用 Resident 和发布事件。

`every_process` 订阅在每个进程各执行一次，在里面提交 Task 或发布事件会让一次 emit 放大成 N 份，所以 `ctx.submit` 与 `ctx.emit` 在这里都返回 500 `task_origin_forbidden`，与事件有哪些订阅者无关，第一次运行就能看到。需要通知其他订阅者时由发出原事件的代码一并 emit；需要只执行一次时去掉 `every_process`，或改用 `durable`。

`resident`、`push`、`broadcast` 在 `every_process` 订阅里不受限，但同样每个进程各执行一次。只该执行一次的副作用写在缺省订阅或 durable 订阅里。

## emit、push 与 broadcast

三个入口都发 `#[event]` 类型，写法相同，都是 `.await?`，`.await` 时才投递；投递对象和返回值不同：

| 入口 | 投给谁 | 返回 |
|---|---|---|
| `ctx.emit(event)` | 服务端的 `#[on]` 订阅者，不写连接 | `Result<(), EmitError>` |
| `ctx.push(uid, event)` | 这个 uid 绑定的全部 WebSocket 连接 | `Result<bool, PushError>`，`Ok(false)` 是对方此刻离线 |
| `ctx.broadcast(topic, event)` | 加入这个 topic 的全部 WebSocket 连接，不等确认 | `Result<(), BroadcastError>` |

三者的错误经 `?` 都转成 `AppErr`。投给 Livecell 页面写 `ctx.livecell()?.broadcast(topic, effect)`，与这里的 `broadcast` 同样按 topic 寻址；按登录用户投给页面的是 `ctx.livecell()?.notify(uid, notice)`。push 与 broadcast 的结局见 [WebSocket](03-websocket.md)。

## durable 订阅

durable 订阅至少执行一次，下例在订单付款后发回执：

<!-- 不编译：只示意写法，send_receipt 与 Mailer 的完整写法见 examples/mailer 的 src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}

ctx.emit(OrderPaid { order_id, .. }).key(format!("order:{order_id}")).await?;
```

`ctx.delivery_key()` 对同一事件、同一订阅者的每次重试都相同，用作下游服务的幂等键或去重表主键。

发布写法与其他事件相同。`emit` 先为每个 durable 订阅者接纳一条持久 Task，再把同一事件投给缺省订阅和 `every_process` 订阅；接纳 durable 投递需要 Task 存储，经 `kxed::App` 启动时有 durable 订阅者就打开它：按 `tasks.storage.url` 打开，没写时沿用 SQL 业务库，规则见 [CONFIGURATION](../CONFIGURATION.md)。

给已上线的事件新增 durable 订阅者后，发布写法不用改，下面几种发布的结果会变：

| 条件 | 新增 durable 订阅者之前 | 之后 |
|---|---|---|
| Task 存储 | 不需要 | 按 `tasks.storage.url` 打开，没写时沿用 SQL 业务库（规则见 CONFIGURATION）；多进程部署要指向共享库 |
| 载荷上限 | Event 帧上限 | 每条投递记录要装进 Task 输入上限，装不下返回 413 |
| 缺省与 `every_process` 订阅者全部满载 | 503 `busy` | 持久记录已接纳，返回 `Ok`，只计指标 |

发布方遇到 `CommitUnknown` 或 `PartiallyAdmitted` 时原样重发即可：带 `.key(..)` 时同一 key、同一内容不会重复投递 durable 订阅者，不带 `.within` 时缺省与 `every_process` 订阅者每次都会执行。key 的合法性总按 Task 幂等键的规则判定，非法时返回 400 `task_invalid_idempotency_key`，与 `Submit::key` 相同。

键来自可选的 `Idempotency-Key` 请求头时，handler 参数写 `Option<kxed::http::extract::IdempotencyKeyHeader>`，再写 `.maybe_key(key)`（见 [幂等键请求头](02-http.md#幂等键请求头)），`None` 等于不设键。

失败时按错误的 `class()` 处理：确定没执行和结果未知的失败按退避重试，结局已定的失败（如 4xx）直接进死信。`AppErr::internal` 属于结果未知，会重试。错误文本多长都按分类处理，进了死信后 `dead_letters` 的 `failure` 写明订阅者、Event 与原因。分类见 [失败分类](../GLOSSARY.md#失败分类)。

每条投递记录是一条 Task 输入，载荷上限比 Event 帧小，有 durable 订阅者或带 `.within` 的发布装不下时 `emit` 在提交前返回 413；大附件写进对象存储，事件只带引用。

## 与业务写入同提交

规则只有一条：不带 `.within` 立即派发；带 `.within(&txn)` 时全部订阅者在事务提交后才执行，回滚则一个都不执行。

下单 handler 的完整写法：

<!-- 不编译：本篇工程没有打开 seaorm-sqlite，也没有 orders 实体；同一流程在 examples/task-queues/src/orders.rs 编译并由示例测试运行 -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set};

#[event]
pub(crate) struct OrderPlaced {
    id: i64,
}

pub(crate) async fn place_order(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    let txn = ctx.db()?.begin_write().await?;
    order::ActiveModel { id: Set(id) }.insert(&txn).await?;
    ctx.emit(OrderPlaced { id }).within(&txn).await?;
    txn.commit().await?;
    Ok(StatusCode::CREATED)
}
```

应用打开 `seaorm-sqlite` feature，注册 `SeaOrmPlugin`，在 `config/database.toml` 写 `url`；`order` 是 `orders` 表的实体，表由迁移建好，实体与迁移的写法见 [关系数据库](16-database.md)。事务用 `begin_write().await?` 开（prelude 已引入），要求 Task 存储与事务在同一个库上。应用有 Task 声明或 durable 订阅者时只写 `database.url` 就满足：`tasks.storage.url` 没写而 `database.url` 指向 SQL 库（内存 SQLite 除外）时，Task 存储缺省就用业务库，只有要把 Task 放到别的库时才写 `tasks.storage.url`。

可运行的完整应用见 [task-queues 示例的下单与业务事务](../../examples/task-queues/README.md#下单与业务事务)，它在同一个事务里还用 `.within` 提交了扣款 Task。

`.within` 在事务里为每个 durable 订阅者写一条持久记录，另写一条提交后派发缺省与 `every_process` 订阅者的记录，所以订阅者读得到这一事务写入的行。没有 durable 订阅者的事件也这样处理，`.key` 对这两类记录都去重。

`.within` 只收 `&sea_orm::DatabaseTransaction`，传连接池或普通连接编译失败。报错的原因与改法见[排查](troubleshooting.md)与 [SPEC 第 7.9 节](../SPEC.md#79-event)。

只有缺省订阅者、没有 Task 声明的应用要显式写 `tasks.storage.url`，取值与 `database.url` 相同：沿用的业务库只在应用有 Task 声明或 durable 订阅者时打开，不用 Task 的应用因此不会在业务库里建 Task 表；显式写的、缺省文件与内存 SQLite 以外的 SQL 库，`kxed::App` 照样打开。提交后的派发由投递 Task 执行，进程在派发后、记录确认前崩溃时会再派发一次，所以这条路径上缺省与 `every_process` 订阅者是至少一次，要按幂等写。

## 改名

已上线的 durable 订阅者改函数名时，先写 `name = ".."` 固定原来的名字，或把旧名字写进 `aliases`，上线后用 `requeue_dead` 重放改名期间进了死信的投递：

<!-- 不编译：只示意属性写法，OrderPaid 与 durable 订阅者的完整写法见 examples/mailer 的 src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable, name = "billing.on_paid", aliases = ["on_paid"])]
async fn send_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

名字的缺省值与匹配顺序见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

## 测试

`kxed::testing::TestApp` 记下本进程发布成功的事件，`emitted::<E>()` 按发布顺序取出某个 Event 类型，测试据此断言发了什么。`TestApp` 在 kxed 的 `testing` feature 里，只给测试打开。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

新建 `src/tests.rs`：

```rust
use crate::ws;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_message_is_emitted_as_chat_posted() {
    let app = TestApp::start(App::new().ws("/ws", ws::chat)).await.unwrap();
    let mut socket = app.ws("/ws").await.unwrap();
    socket.send_text(r#"{"room":"lobby","user":"alice"}"#).await.unwrap();
    socket.recv_text().await.unwrap();
    socket.send_text(r#"{"text":"hello"}"#).await.unwrap();
    socket.recv_text().await.unwrap();
    assert_eq!(app.emitted::<ws::ChatPosted>().len(), 1);
    socket.close().await.unwrap();
    app.shutdown().await.unwrap();
}
```

`src/main.rs` 挂上测试模块，到这一步 `src/main.rs` 的完整内容是：

```rust
mod rooms;
#[cfg(test)]
mod tests;
mod ws;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

然后运行 `cargo test`。测试写在 binary 自己的模块里，不放进 `tests/` 目录，原因见 [HTTP 的自动化测试](02-http.md#自动化测试)。

订阅者照常执行。被拒的发布不在记录里。带 `.within(&txn)` 的发布在事务提交、本进程执行提交后派发时才出现在记录里，事务回滚则不出现，与订阅者是否执行一致；覆盖了 `tasks.execution.enabled = false` 时它也不出现。这类记录异步出现，断言前用 `app.wait_until("OrderPlaced is published", |app| !app.emitted::<OrderPlaced>().is_empty()).await` 等。

`push` 与 `broadcast` 也有记录：`app.broadcasts::<E>("room:lobby")` 按 topic、`app.pushes::<E>(uid)` 按用户取出 `ctx.broadcast`、`ctx.push` 返回 `Ok` 的 `E`，没有连接加入 topic、对方离线（`Ok(false)`）也算，测试不必先建 WebSocket。

断言与 Task 的三个提交断言一一对应，失败时按 JSON 列出实际记录：

- 按条件：`assert_emitted::<E>(|event| ..)`、`assert_broadcast::<E>(topic, |event| ..)` 与 `assert_pushed::<E>(uid, |event| ..)`。
- 按次数：`assert_emitted_times::<E>(n)`、`assert_broadcast_times::<E>(topic, n)` 与 `assert_pushed_times::<E>(uid, n)`。
- 什么都没发出：`assert_nothing_emitted()`、`assert_nothing_broadcast()` 与 `assert_nothing_pushed()`。

应用有 Task 声明或 durable 订阅者、测试配置只覆盖 `database.url`（不是 `sqlite::memory:`）时 Task 存储沿用这个业务库，`.within(&txn)` 不用再写 `tasks.storage.url`；只有缺省订阅者的应用照 [与业务写入同提交](#与业务写入同提交) 显式写 `tasks.storage.url`，否则 `.within` 返回 500 `event_transaction_unsupported`。

## 参考

- [SPEC 第 7.9 节](../SPEC.md#79-event)：Event 与订阅合同
- [mailer 示例](../../examples/mailer/README.md)：durable 订阅发事务邮件
- [跑多进程](10-cluster.md)：多进程下几种订阅的执行次数
