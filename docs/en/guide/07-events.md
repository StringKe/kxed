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

Create `src/rooms.rs`; the room only counts in memory, and persisting and rebuilding are in [Resident](06-resident.md):

```rust
use kxed::prelude::*;

pub(crate) struct ChatRoom {
    posts: u64,
}

/// Writes one message; the reply is the message count after the write.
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

/// Returns the message count after the write, used as the sequence number of the Event.
pub(crate) async fn append(ctx: &AppCtx, room: &str) -> Result<u64, AppErr> {
    Ok(ctx.resident::<ChatRoom>(ResidentId::new(room)?)?.call(Say).await?)
}
```

Create `src/ws.rs`:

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

/// The first frame is a join; every later frame is one message.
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

`src/main.rs`:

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

`ChatPosted` has one more field, `seq`, than on the [WebSocket](03-websocket.md) page, so its shape changes and it explicitly writes `version = 2`: during a rolling upgrade old and new processes reject the other version of this Event instead of decoding misaligned fields. `metrics_renderer` can be registered only once; to output several groups of counters, join them in the same closure.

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
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello","seq":1}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts'
```

Expected output; with one process each subscriber ran once:

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## Three kinds of subscription

| Subscription | Where it runs | Use in this example |
|---|---|---|
| `#[on(ChatPosted)]` | Once on every process | Per-process counting, the equivalent of each process's own cache |
| `#[on(ChatPosted, once)]` | Once, on the process that emitted | Broadcast to the topic; a broadcast already fans out to connections on other processes, so it runs only once |
| `#[on(ChatPosted, durable)]` | At least once through a durable Task, triggered only by `emit_durable` | Not used here, see [SPEC section 7.9](../../SPEC.md#79-event) |

A subscriber is an `async fn` that takes the event itself, or `(ctx: &AppCtx, event)`; the last segment of the first parameter's type must be `AppCtx`, so `&kxed::AppCtx` works and a type alias does not. It returns `()` or `Result<(), E>`, and `Err` counts as one failed delivery.

`emit` itself does not wait for subscribers to finish and returns `Result<(), Reject>`. When there are subscribers but none of them accepted the event (every local subscriber queue is full and no peer accepted it), it returns `Reject::Busy`, which becomes 503 `busy` through `?`, and the drop is counted in `kxed_event_drop_total`. One process and many processes get the same outcome, so a load test on one process already exercises the overload branch. It returns `Ok` as soon as this process or any peer accepted the event, and also when there are no subscribers at all. Use `emit_durable` for events that must be delivered.

## What a subscriber may do

A default subscriber `#[on(E)]` cannot admit Tasks: `ctx.submit`, `submit_at`, `submit_after` and `schedule_cron` compile, but at run time return `TaskSubmitError::ForbiddenOrigin` or `CronScheduleError::ForbiddenOrigin`, which becomes 500 `task_forbidden_origin` through `?`; the error text says that neither `#[on(E)]` nor a subscriber triggered by its emit may submit, and points to `#[on(E, durable)]` and the emitting side.

A default subscriber runs once on every process, so submitting there would turn one emit into N Tasks. `#[on(E, once)]` runs once on the emitting process and `#[on(E, durable)]` is itself a durable Task, so both may submit Tasks, call `schedule_cron` and `emit_durable`, for example a durable subscriber that submits a receipt Task when an order event arrives. A `once` subscriber keeps the origin of the side that emitted the Event, so a `once` subscriber triggered by an emit inside a default subscriber also returns `ForbiddenOrigin`.

The error type of a durable subscriber must implement `CallFailure` and is judged by `retry_class()`: every 4xx, a `Settled` variant of `#[derive(CallFailure)]` and a `Settled` converted from a framework error go straight to the dead letters; 503, 502, 504, a 500 without a recorded class such as `AppErr::internal` (which is what an SMTP timeout becomes through `.map_err(AppErr::internal)?`, and still is after being wrapped in a `transparent` variant or converted again through `app_err_of`), and any other error not classified `Settled` are retried with backoff.

`emit`, `resident`, `push` and `broadcast` are not subject to this rule, but in a default subscriber they also run once on every process; work that must run once goes into a `once` or `durable` subscriber or onto the emitting side. The full rules are in [SPEC section 7.9](../../SPEC.md#79-event).

## Deduplicating durable subscriptions

A durable subscriber runs at least once, so its side effects must be deduplicated. When the subscriber takes a `ctx: &AppCtx` parameter, `ctx.durable_delivery_key()` returns the stable key of this delivery: it is the same on every retry of one event for one subscriber, so it can serve as the primary key of a dedup table or as the idempotency key of a downstream service.

The publisher may need to resend too: every `emit_durable` call is a new event, so resending after `CommitUnknown` or `PartiallyAdmitted` runs the subscribers that were already admitted again. When the event has a stable business identifier such as an order number, use `emit_durable_with_key(IdempotencyKey::new(format!("order:{order_id}"))?, event)` instead; resending with the same key and content does not deliver again, and `emit_durable_in_with_key` is the transactional form.

Each durable delivery record is a Task input, so the payload limit is about 2.5 KiB smaller than for a plain `emit`: the event payload plus the identity and the subscriber name must fit `kxed::limits::MAX_TASK_INPUT_BYTES`. When any subscriber's record does not fit, `emit_durable` returns `Encode(Reject::TooLarge)` (413) before submitting anything, and no subscriber is admitted; keep large attachments in object storage and carry a reference in the event.

## Renames

Delivery records find their subscriber by its persistent identity. Renaming the function or the crate of a durable subscriber already in production takes three steps: pin its persistent identity with `identity = ".."`, put the old name from the `durable` line of the check report into `aliases`, and after the release replay the deliveries that went to the dead letters during the rename with `requeue_dead`. The example renames `on_paid` to `send_receipt`:

<!-- not compiled: shows only the attribute; the complete OrderPaid and durable subscriber are in src/paid.rs of examples/mailer -->
```rust,ignore
#[on(OrderPaid, durable, identity = "billing.on_paid", aliases = ["chat_backend::on_paid"])]
async fn send_receipt(ctx: &AppCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

The default identities, the matching order and the exception for same-named functions are in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名).

## Reference

- [SPEC section 7.9](../../SPEC.md#79-event): the Event and subscription contract
- [mailer example](../../../examples/mailer/README.md): transactional mail from a durable subscription
- [Running several processes](10-cluster.md): how often each kind of subscription runs with several processes
