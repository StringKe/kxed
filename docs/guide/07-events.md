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

新建 `src/rooms.rs`，房间只在内存里计数，落盘与重建的写法见 [Resident](06-resident.md)：

```rust
use kxed::prelude::*;

pub(crate) struct ChatRoom {
    posts: u64,
}

/// 写入一条消息，reply 是写入后的消息数。
#[derive(Deserialize, Serialize)]
pub(crate) struct Say;

#[resident(namespace = "chat.room", max_call = 1024, max_reply = 1024)]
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

/// 返回写入后的消息数，作为 Event 的序号。
pub(crate) async fn append(ctx: &AppCtx, room: &str) -> Result<u64, AppErr> {
    Ok(ctx.resident::<ChatRoom>(ResidentId::new(room)?)?.call(Say).await?)
}
```

新建 `src/ws.rs`：

```rust
use crate::rooms;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

static FANNED_OUT: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
struct Incoming {
    text: String,
}

#[event(version = 2)]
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
    socket.bind(Uid(Bytes::from(join.user.clone())))?;
    socket.join(&format!("room:{}", join.room))?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let seq = rooms::append(socket.app(), &join.room).await?;
        socket.emit(ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
            seq,
        })?;
    }
    Ok(())
}

#[on(ChatPosted, once)]
async fn fan_out(ctx: &AppCtx, event: ChatPosted) {
    FANNED_OUT.fetch_add(1, Ordering::Relaxed);
    let topic = format!("room:{}", event.room);
    if let Err(error) = ctx.broadcast(&topic, event) {
        kxed::tracing::warn!(%error, %topic, "room broadcast was not fully delivered");
    }
}

#[on(ChatPosted)]
async fn count(_event: ChatPosted) {
    SEEN.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_posts_fanned_out_total counter\nchat_posts_fanned_out_total {}\n# TYPE chat_posts_seen_total counter\nchat_posts_seen_total {}\n",
        FANNED_OUT.load(Ordering::Relaxed),
        SEEN.load(Ordering::Relaxed)
    )
}
```

`src/main.rs`：

```rust
mod rooms;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .ws("/ws", ws::chat)
        .metrics_renderer(ws::render_metrics)
        .run()
        .await
}
```

`ChatPosted` 比 [WebSocket](03-websocket.md) 篇多了 `seq` 字段，形状变了，所以显式写 `version = 2`：滚动升级期新旧进程会拒收对方版本的这类 Event，而不是按旧字段错位解码。`metrics_renderer` 只能注册一次，要输出多组计数时在同一个闭包里拼起来。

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
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello","seq":1}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts'
```

预期输出，单进程时两个订阅者各执行一次：

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## 三种订阅

| 订阅 | 执行位置 | 本例用途 |
|---|---|---|
| `#[on(ChatPosted)]` | 每个进程各执行一次 | 进程内计数，相当于各进程自己的缓存 |
| `#[on(ChatPosted, once)]` | 只在 emit 所在进程执行一次 | 广播到 topic；广播自己会扇出到其他进程上的连接，所以只做一次 |
| `#[on(ChatPosted, durable)]` | 经持久 Task 至少执行一次，只由 `emit_durable` 触发 | 本例不用，见 [SPEC 第 7.9 节](../SPEC.md#79-event) |

订阅函数是 `async fn`，参数是事件本身，或者 `(ctx: &AppCtx, event)`；首参类型的末段必须是 `AppCtx`，`&kxed::AppCtx` 可以，类型别名不被接受。返回 `()` 或 `Result<(), E>`，`Err` 记为一次失败的投递。

`emit` 本身不等订阅者执行完，返回 `Result<(), Reject>`。有订阅者却没有任何一方接纳时（本机订阅者队列全满，也没有对端接纳）返回 `Reject::Busy`，经 `?` 成为 503 `busy`，丢弃计入 `kxed_event_drop_total`；单进程与多进程得到同一结局，压测时就能看到过载分支。本机或任一对端接纳即返回 `Ok`，没有任何订阅者时同样是 `Ok`。必须送达的事件用 `emit_durable`。

## 订阅里能做什么

缺省订阅 `#[on(E)]` 里不能接纳 Task：`ctx.submit`、`submit_at`、`submit_after` 与 `schedule_cron` 编译能通过，运行时返回 `TaskSubmitError::ForbiddenOrigin` 或 `CronScheduleError::ForbiddenOrigin`，经 `?` 成为 500 `task_forbidden_origin`，错误文案写明 `#[on(E)]` 与由它 emit 触发的订阅都不能提交，改到 `#[on(E, durable)]` 或发出 Event 的一侧。

缺省订阅在每个进程各执行一次，在这里提交会让一次 emit 变成 N 个 Task。`#[on(E, once)]` 只在 emit 所在进程执行一次，`#[on(E, durable)]` 本身是一条持久 Task，两者里可以提交 Task、`schedule_cron` 与 `emit_durable`，例如 durable 订阅者收到订单事件后提交发送回执的 Task。`once` 订阅沿用发出 Event 一方的来源，在缺省订阅里 emit 触发的 `once` 订阅同样返回 `ForbiddenOrigin`。

durable 订阅的错误类型必须实现 `CallFailure`，按 `retry_class()` 判定：4xx、`#[derive(CallFailure)]` 的 `Settled` 变体与框架错误转来的 `Settled` 直接进死信；503、502、504、`AppErr::internal` 这类没有记录分类的 500（SMTP 超时经 `.map_err(AppErr::internal)?` 传出时就是它，包进 `transparent` 变体或再经 `app_err_of` 转换后仍是）与其他非 `Settled` 的错误按退避重试。

`emit`、`resident`、`push`、`broadcast` 不受这道限制，但在缺省订阅里同样每个进程各执行一次，需要只执行一次的写在 `once` 或 `durable` 订阅里，或放到发出 Event 的一侧。完整规则见 [SPEC 第 7.9 节](../SPEC.md#79-event)。

## durable 订阅的去重

durable 订阅至少执行一次，副作用要能去重。订阅者带上 `ctx: &AppCtx` 参数后，`ctx.durable_delivery_key()` 返回这次投递的稳定键：同一事件、同一订阅者的每次重试都相同，可以作为去重表的主键或下游服务的幂等键。

发布方也可能需要重发：`emit_durable` 每次调用都是一个新事件，遇到 `CommitUnknown` 或 `PartiallyAdmitted` 时原样重发会让已接纳的订阅者再执行一次。事件有业务上的稳定标识（如订单号）时改用 `emit_durable_with_key(IdempotencyKey::new(format!("order:{order_id}"))?, event)`，同一 key、同一内容的重发不会重复投递，事务里对应 `emit_durable_in_with_key`。

durable 的每条投递记录是一条 Task 输入，载荷上限比普通 `emit` 小约 2.5 KiB：事件 payload 加 identity 与订阅者名要装进 `kxed::limits::MAX_TASK_INPUT_BYTES`，任一订阅者装不下时 `emit_durable` 在提交前返回 `Encode(Reject::TooLarge)`（413），所有订阅者都不接纳；大附件写进对象存储，事件只带引用。

## 改名

投递记录按订阅者的持久身份找回它。已上线的 durable 订阅者改函数名或 crate 名时按三步走：先写 `identity = ".."` 固定持久身份，再把预检报告里旧的 `durable` 行名字写进 `aliases`，上线后用 `requeue_dead` 重放改名期间进了死信的投递。下例把 `on_paid` 改名为 `send_receipt`：

<!-- 不编译：只示意属性写法，OrderPaid 与 durable 订阅者的完整写法见 examples/mailer 的 src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable, identity = "billing.on_paid", aliases = ["chat_backend::on_paid"])]
async fn send_receipt(ctx: &AppCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

缺省身份、匹配顺序与同名函数的例外见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

## 参考

- [SPEC 第 7.9 节](../SPEC.md#79-event)：Event 与订阅合同
- [mailer 示例](../../examples/mailer/README.md)：durable 订阅发事务邮件
- [跑多进程](10-cluster.md)：多进程下两种订阅的执行次数
