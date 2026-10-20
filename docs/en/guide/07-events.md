# Event subscriptions

This page first writes each WebSocket message into a room Resident to get a sequence number, then publishes it as an Event that two subscribers broadcast and count.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-events"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/rooms.rs`; the room only counts in memory, and persisting and rebuilding are in [Resident's persistence and rebuild](06-residents.md#persistence-and-rebuild):

```rust
use kxed::prelude::*;

pub(crate) struct ChatRoom {
    posts: u64,
}

/// Writes one message; the reply is the message count after the write.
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

Create `src/ws.rs`:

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

/// The first frame is a join; every later frame is one message.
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

`src/main.rs`:

```rust
mod rooms;
mod ws;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

Declaring `#[event]` and `#[on]` registers them, so nothing is registered on `App`. Counters recorded with `kxed::metrics::counter!` appear in `/metrics` automatically, with no Prometheus text to assemble by hand.

For the demo this page lets the client report its own `user` in the first frame, so any client can claim someone else's uid, receive the `push` meant for them and post under their name. A real application takes the uid only from the authenticated identity: `socket.bind(socket.require_identity().await?.uid())?`, a uid that carries the guard so revoking the credentials can close the connection; the `user` of `ChatPosted` comes from the same identity, not from a field the client sent. See the [authentication guide](13-auth.md) for signing in and the [security boundary of the full-backend example](../../../examples/full-backend/README.md#安全边界) for the complete approach.

## Verification

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

Two lines are expected back; `seq` is the message count of the room after the write:

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello","seq":1},"topic":"room:lobby"}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts' | sort
```

Expected output; with one process each subscriber ran once:

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## Three kinds of subscription

| Subscription | Where it runs | Use in this example |
|---|---|---|
| `#[on(ChatPosted)]` | Once, only on the process that emitted | Broadcast to the topic; a broadcast already fans out to connections on other processes, so it runs only once |
| `#[on(ChatPosted, every_process)]` | Once on every process | Each process's own counting or cache invalidation |
| `#[on(ChatPosted, durable)]` | At least once through a durable Task | Not used here, see below |

Publishing has one form, `ctx.emit(event).await`, which delivers to all three kinds as their declarations say: when another module later adds a durable subscriber to this event, the publishing code stays the same, and how the outcome of a publish changes is listed in [Durable subscriptions](#durable-subscriptions). `ctx.emit(e)` publishes nothing until it is awaited; clippy's `let_underscore_future` flags `let _ = ctx.emit(e);`, and at run time it also writes a warn.

A subscriber is an `async fn` that takes the event itself, or `(ctx: &AppCtx, event)`; the first parameter of a durable subscriber can also be `ctx: &TaskCtx`. It returns `()` or `Result<(), E>`, and `Err` counts as one failed delivery. The `ctx` of a subscriber does not carry the publisher's request: `ctx.identity()` is always `None`, and [`require_role` and `require_permission`](13-auth.md#roles-and-permissions) always return 401; when you need the publisher's identity, put the user id in a field of the Event.

`emit` does not wait for subscribers to finish. When every side that could accept the event is full it returns `EmitError::Emit(Reject::Busy)` (`error.reject()` extracts the `Reject`), which becomes 503 with `Retry-After` through `?`; when the event has `durable` subscribers and their records were accepted, a rejection by ordinary subscribers is not an error; with no subscribers at all it also returns `Ok`. An HTTP handler that emits only after a business write uses `.await.after_side_effect()?` so the client does not resend on the 503, see [Returning errors](02-http.md#returning-errors). Declare a subscriber `durable` when it must run. The contract is in [SPEC section 7.9](../../SPEC.md#79-event).

An Event's name is both its cross-process identity and the `kind` in the WebSocket envelope; this example does not write one, so `kind` is `ChatPosted`. To pin it, write `#[event(name = "chat.posted")]`. When adding a field to an Event already in production, write `#[serde(default)]`; the rules are in [SPEC's payload encoding and compatibility](../../SPEC.md#710-载荷编码与兼容). Binary fields in Events, Tasks and Resident messages use `Bytes` (exported by the prelude), not `Vec<u8>`: a plain `Vec<u8>` is encoded as an integer array and roughly doubles in size.

## What a subscriber may do

An `every_process` subscriber only does work local to its process, such as clearing a local cache. Default and durable subscribers may submit Tasks, register Crons, call Residents and publish events.

An `every_process` subscriber runs once on every process, so submitting a Task or publishing an event inside it would multiply one emit by N; `ctx.submit` and `ctx.emit` both return 500 `task_origin_forbidden` there, whatever subscribers the event has, so the first run shows it. When other subscribers must be told, the code that emitted the original event emits that one too; when the work must run once, drop `every_process` or switch to `durable`.

`resident`, `push` and `broadcast` are not restricted in an `every_process` subscriber, but they also run once on every process. Side effects that must happen once go into a default or durable subscriber.

## emit, push and broadcast

All three send an `#[event]` type and are written the same way, `.await?`, delivering when awaited; they differ in whom they deliver to and what they return:

| Entry | Delivers to | Returns |
|---|---|---|
| `ctx.emit(event)` | the server-side `#[on]` subscribers, never a connection | `Result<(), EmitError>` |
| `ctx.push(uid, event)` | every WebSocket connection bound to the uid | `Result<bool, PushError>`; `Ok(false)` means the user is offline right now |
| `ctx.broadcast(topic, event)` | every WebSocket connection that joined the topic, without waiting for acknowledgement | `Result<(), BroadcastError>` |

All three errors become `AppErr` through `?`. To deliver to Livecell pages, write `ctx.livecell()?.broadcast(topic, effect)`, which addresses by topic like `broadcast` here; delivering to a signed-in user's pages is `ctx.livecell()?.notify(uid, notice)`. The outcomes of push and broadcast are in [WebSocket](03-websocket.md).

## Durable subscriptions

A durable subscription runs at least once. The example below sends a receipt after an order is paid:

<!-- not compiled: shows the shape only; the complete send_receipt and Mailer are in src/paid.rs of examples/mailer -->
```rust,ignore
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}

ctx.emit(OrderPaid { order_id, .. }).key(format!("order:{order_id}")).await?;
```

`ctx.delivery_key()` is the same on every retry of one event for one subscriber; use it as the idempotency key of a downstream service or the primary key of a dedup table.

Publishing looks the same as for any other event. `emit` first admits one durable Task per durable subscriber, then delivers the same event to the default and `every_process` subscribers; admitting durable deliveries needs Task storage, which `kxed::App` opens whenever a durable subscriber exists: from `tasks.storage.url`, or the SQL business database when it is not set, by the rule in [CONFIGURATION](../../CONFIGURATION.md).

After a durable subscriber is added to an event already in production, the publishing code stays the same, but these publishes end differently:

| Condition | Before the durable subscriber | After |
|---|---|---|
| Task storage | not needed | opened from `tasks.storage.url`, or the SQL business database when it is not set (rule in CONFIGURATION); a multi-process deployment must point it at a shared database |
| Payload limit | the Event frame | every delivery record must fit the Task input limit, otherwise 413 |
| Default and `every_process` subscribers all full | 503 `busy` | the durable records were accepted, so `Ok`, counted in metrics only |

When the publisher gets `CommitUnknown` or `PartiallyAdmitted`, it just resends as is: with `.key(..)`, the same key and content are not delivered twice to durable subscribers, while without `.within` the default and `every_process` subscribers run every time. The key is always checked by the Task idempotency-key rules; an invalid key returns 400 `task_invalid_idempotency_key`, the same as `Submit::key`.

When the key comes from an optional `Idempotency-Key` request header, take `Option<kxed::http::extract::IdempotencyKeyHeader>` as a handler parameter and write `.maybe_key(key)` (see [Idempotency-Key header](02-http.md#idempotency-key-header)); `None` sets no key.

Failures are handled by the error's `class()`: failures that certainly did not run and failures with an unknown result are retried with backoff, and settled failures (such as 4xx) go straight to the dead letters. `AppErr::internal` counts as unknown and is retried. The class decides however long the error text is, and once a delivery is a dead letter, the `failure` returned by `dead_letters` names the subscriber, the Event and the cause. The classes are in [failure classes](../../GLOSSARY.md#失败分类).

Each delivery record is a Task input, so the payload limit is smaller than the Event frame; when a publish with durable subscribers or `.within` does not fit, `emit` returns 413 before submitting. Keep large attachments in object storage and carry a reference in the event.

## Committing with a business write

There is one rule: without `.within` the event is dispatched at once; with `.within(&txn)` every subscriber runs only after the transaction commits, and none runs after a rollback.

The complete order handler:

<!-- not compiled: this guide's project does not enable seaorm-sqlite and has no orders entity; the same flow compiles in examples/task-queues/src/orders.rs and runs in the example's tests -->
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

The application enables the `seaorm-sqlite` feature, registers `SeaOrmPlugin`, and writes `url` in `config/database.toml`; `order` is the entity of the `orders` table, which a migration creates, with the entity and migration written as in [Relational database](16-database.md). Open the transaction with `begin_write().await?` (brought in by the prelude); the Task storage must be on the database the transaction is on. When the application has a Task declaration or durable subscriber, writing `database.url` alone does that: when `tasks.storage.url` is not set and `database.url` names an SQL database (other than in-memory SQLite), the Task storage defaults to the business database, and `tasks.storage.url` is only written to keep Tasks in another database.

A complete runnable application is in [the order transaction of the task-queues example](../../../examples/task-queues/README.md#下单与业务事务), which also submits the charge Task with `.within` in the same transaction.

`.within` writes one durable record per durable subscriber inside the transaction, plus one record that dispatches the default and `every_process` subscribers after the commit, so the subscribers can read the rows this transaction wrote. An event without durable subscribers is handled the same way, and `.key` deduplicates both kinds of record.

`.within` only accepts `&sea_orm::DatabaseTransaction`; passing a pool or a plain connection fails to compile. The causes and fixes of its errors are in [Troubleshooting](troubleshooting.md) and [SPEC section 7.9](../../SPEC.md#79-event).

An application with only default subscribers and no Task declaration sets `tasks.storage.url` explicitly, to the same value as `database.url`: the inherited business database is opened only when the application has a Task declaration or durable subscriber, so an application that does not use Tasks never creates Task tables in its business database; an explicitly set SQL database other than the default file and in-memory SQLite is opened by `kxed::App` anyway. The dispatch after the commit runs as a delivery Task, so a process that crashes after dispatching and before the record is acknowledged dispatches it again; on this path the default and `every_process` subscribers run at least once and must be idempotent.

## Renames

When renaming the function of a durable subscriber already in production, first write `name = ".."` to pin the original name, or put the old name into `aliases`; after the release, replay the deliveries that went to the dead letters during the rename with `requeue_dead`:

<!-- not compiled: shows only the attribute; the complete OrderPaid and durable subscriber are in src/paid.rs of examples/mailer -->
```rust,ignore
#[on(OrderPaid, durable, name = "billing.on_paid", aliases = ["on_paid"])]
async fn send_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

The default names and the matching order are in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名).

## Testing

`kxed::testing::TestApp` records the events this process published, and `emitted::<E>()` returns one Event type in publication order, so a test asserts what was emitted. `TestApp` lives in the kxed `testing` feature and is enabled for tests only.

Append to the end of `Cargo.toml`:

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

Create `src/tests.rs`:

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

`src/main.rs` declares the test module; at this point the complete content of `src/main.rs` is:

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

Then run `cargo test`. The test lives in the binary's own modules, not under `tests/`; the reason is in [HTTP automated tests](02-http.md#automated-tests).

Subscribers still run. Refused publications are not recorded. A publication with `.within(&txn)` appears in the record when the transaction has committed and this process runs the post-commit dispatch, and never after a rollback, matching whether the subscribers run; with `tasks.execution.enabled = false` it does not appear either. Such records appear asynchronously; wait with `app.wait_until("OrderPlaced is published", |app| !app.emitted::<OrderPlaced>().is_empty()).await` before asserting.

`push` and `broadcast` are recorded too: `app.broadcasts::<E>("room:lobby")` by topic and `app.pushes::<E>(uid)` by user return the `E` values for which `ctx.broadcast` or `ctx.push` returned `Ok`, including no connection on the topic and an offline user (`Ok(false)`), so the test does not need a WebSocket first.

The assertions match the three Task submission assertions one to one and list the actual records as JSON when they fail:

- On a condition: `assert_emitted::<E>(|event| ..)`, `assert_broadcast::<E>(topic, |event| ..)` and `assert_pushed::<E>(uid, |event| ..)`.
- On a count: `assert_emitted_times::<E>(n)`, `assert_broadcast_times::<E>(topic, n)` and `assert_pushed_times::<E>(uid, n)`.
- For nothing sent: `assert_nothing_emitted()`, `assert_nothing_broadcast()` and `assert_nothing_pushed()`.

When the application has a Task declaration or durable subscriber and the test configuration overrides only `database.url` (not `sqlite::memory:`), Task storage stays in that business database, so `.within(&txn)` needs no `tasks.storage.url`; an application with only default subscribers sets `tasks.storage.url` explicitly as in [Committing with a business write](#committing-with-a-business-write), otherwise `.within` returns 500 `event_transaction_unsupported`.

## Reference

- [SPEC section 7.9](../../SPEC.md#79-event): the Event and subscription contract
- [mailer example](../../../examples/mailer/README.md): transactional mail from a durable subscription
- [Running several processes](10-cluster.md): how often each kind of subscription runs with several processes
