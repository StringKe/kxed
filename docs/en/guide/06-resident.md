# Resident: stateful rooms

This page writes a chat room Resident: calls run serially, state can be rebuilt from storage, and only one instance in the whole cluster changes it at any moment.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-resident"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/rooms.rs`:

```rust
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// This guide uses an in-process table instead of real storage. It is not shared across processes; a real
/// business uses a database or other cluster-readable storage here, so `activate` can rebuild state on a new owner.
static STORE: LazyLock<Mutex<HashMap<String, RoomState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Default)]
struct RoomState {
    posts: u64,
    last: String,
}

fn load(room: &str) -> RoomState {
    STORE
        .lock()
        .expect("room store lock")
        .get(room)
        .cloned()
        .unwrap_or_default()
}

fn save(room: &str, state: &RoomState) {
    STORE
        .lock()
        .expect("room store lock")
        .insert(room.to_owned(), state.clone());
}

pub(crate) struct ChatRoom {
    room: String,
    state: RoomState,
    unsaved: u64,
}

/// Writes one message; the reply is the message count after the write.
#[derive(Deserialize, Serialize)]
pub(crate) struct Say(String);

#[derive(Deserialize, Serialize)]
pub(crate) struct Snapshot;

#[derive(Deserialize, Serialize)]
pub(crate) struct RoomSnapshot {
    posts: u64,
    last: String,
    unsaved: u64,
}

#[resident(
    namespace = "chat.room",
    max_call = 1024,
    max_reply = 1024,
    idle = "10m",
    tick = "5s",
)]
impl Resident for ChatRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let room = ctx.id().as_str().to_owned();
        let state = load(&room);
        Ok(ChatRoom {
            room,
            state,
            unsaved: 0,
        })
    }

    async fn tick(&mut self, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        if self.unsaved > 0 {
            save(&self.room, &self.state);
            self.unsaved = 0;
        }
        Ok(())
    }

    async fn deactivate(&mut self, _reason: kxed::DeactivateReason) {
        save(&self.room, &self.state);
        self.unsaved = 0;
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.state.posts += 1;
        self.state.last = text;
        self.unsaved += 1;
        Ok(self.state.posts)
    }
}

#[handles]
impl Handles<Snapshot> for ChatRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, _ctx: &ResidentCtx) -> Result<RoomSnapshot, AppErr> {
        Ok(RoomSnapshot {
            posts: self.state.posts,
            last: self.state.last.clone(),
            unsaved: self.unsaved,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SayRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct SayResponse {
    posts: u64,
}

pub(crate) async fn say(
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<SayRequest>,
) -> Result<Json<SayResponse>, AppErr> {
    let posts = append(&ctx, &room, request.text).await?;
    Ok(Json(SayResponse { posts }))
}

/// The write entry shared by HTTP and WebSocket; returns the message count after the write.
pub(crate) async fn append(ctx: &AppCtx, room: &str, text: String) -> Result<u64, AppErr> {
    Ok(room_ref(ctx, room)?.call(Say(text)).await?)
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(room_ref(&ctx, &room)?.call(Snapshot).await?))
}

fn room_ref(ctx: &AppCtx, room: &str) -> Result<ResidentRef<ChatRoom>, AppErr> {
    Ok(ctx.resident::<ChatRoom>(ResidentId::new(room)?)?)
}
```

`src/main.rs`:

```rust
mod rooms;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say));
        })
        .run()
        .await
}
```

`#[resident(...)]` goes on the `impl Resident for Type { .. }` block written by the business, which contains only `activate`, `tick` and `deactivate`; the macro fills in the associated types, constants and message dispatch. Each message is a separate type with an `impl Handles<Message> for Type` marked `#[handles]`, which declares the `Reply` of that message and implements `handle`. `#[handles]` registers the message on this Resident, and an impl without it fails to compile.

## Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed'
```

Expected output (`<n>` is the `tick` count, which grows with uptime and is at least `1`):

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_resident_tick_total <n>
kxed_placement_primed 1
```

`unsaved` is greater than `0` before a `tick` persists the room and returns to zero afterwards, so the commands above `sleep 6` past one tick interval before reading the snapshot.

## Declaration parameters

| Parameter | Required | Notes |
|---|---|---|
| `max_call`, `max_reply` | No | Encoded byte limits, 16 KiB each when omitted (the same default as `#[task]`), at most `65024` (64 KiB minus 512 bytes reserved for the frame header) |
| `error` | No | Business error type shared by every message, `Serialize + DeserializeOwned + Clone`; `AppErr` when omitted |
| `namespace` | No | Defaults to the type name. It is the only identity of the entity kind and the source of the wire key; changing it means a different kind of entity |
| `tick` | No | humantime string such as `tick = "5s"`; omitted means no periodic callback |
| `idle` | No | humantime string; `"0s"` keeps the entity resident until it migrates or the process exits; when omitted the process-level `residents.idle_timeout` (default `5m`) applies |
| `version` | No | Defaults to `1`; when the owner's version differs the caller gets `NotRegistered`. Raise it when changing the `error` type |

On the wire each message is identified by the last segment of its type name, and `#[handles(message = "Say")]` can pin it explicitly. Renaming a message type means a different message, and during a rolling upgrade old owners answer the new name with `NotRegistered`. The shapes of the message and the reply each count toward the fingerprint, so changing fields also requires a new message name or a higher `version`.

## Rebuild and tick

`activate` is the only rebuild entry point. The framework never moves memory between processes: when ownership moves to another process, the old owner deactivates with `Relocated` and the new owner runs `activate` again, where the business reads state back from its own storage.

`deactivate` decides whether to persist, and `ctx.fence()` is a monotonically increasing 64-bit token that lets the storage layer use `UPDATE ... SET fence = $fence ... WHERE fence <= $fence` as an optimistic lock against split brain; the fence does not change within one activation, so equal values must pass, and only a larger fence in storage means another owner has taken over.

With real storage, `activate` must first run a conditional update that only writes the fence and then read the state back (for example a single `UPDATE` with `RETURNING`); otherwise a late write from the predecessor still succeeds, or lands between the read and the fence bump, and is overwritten on the new owner's next save. The full SQL is in [`examples/resident-sql`](../../../examples/resident-sql/README.md).

`tick` and every `handle` share one actor loop, so they own `&mut self` exclusively, never run concurrently with calls, and fire only on the current owner. The first tick waits a full interval, ticks missed while the process was stalled are not replayed, and a tick does not reset the idle timer.

## Calls and errors

`ctx.resident::<R>(id)` comes from the extension trait `AppCtxResidents`, which the prelude imports anonymously (named path `kxed::AppCtxResidents`), and returns `ResidentError::Closed` when the process has no Resident service or the service has drained or closed. `ResidentRef` has no lifetime and can be cloned and held across awaits.

`call(message)` returns the reply declared for that message type, so `call(Say(..))` yields a `u64` directly with no other reply variants to match; `call` uses `residents.call_timeout` (default `5s`) as its deadline, `call_until(message, deadline)` sets one explicitly, and `notify(message)` delivers without waiting for a reply.

Callers write no retry loops. `Unavailable` and `Busy` during membership changes are absorbed by `residents.call_retry` (default 3 attempts) within the same call deadline; retries never extend the call past its deadline.

At `N=1` the candidate set is always the local process: a room activates locally on its first call and ticks in this process. At `N>1` the same code applies unchanged: the owner of each `(namespace, id)` is chosen by HRW over the placement view, and only the owner activates it and fires its ticks.

Placement is valid only when the participating processes see the same membership view: when the number of members agreeing with the local view fingerprint is below quorum (derived from `fabric.placement.expected_nodes`, see [Running several processes](10-cluster.md)), activations and calls all return `ResidentCallError::Unavailable`, and the framework never creates a second owner for the sake of availability.

`ResidentCallError` and `ResidentError` both convert to `AppErr`, so handlers can use `?` directly. Business errors pass through their own conversion to `AppErr`: in this example the error type is the default `AppErr`, so the status and code returned from `handle` reach the HTTP client unchanged, while `AppErr::internal` still gives the client only `internal error`. Framework errors convert as in the table below, with a code in the response:

| `ResidentCallError` | Status | code | Meaning |
|---|---|---|---|
| `Unavailable`, `Busy`, `Superseded`, `Closed`, `NotRegistered` | 503 with `Retry-After: 1` | `resident_unavailable`, `resident_busy`, `resident_superseded`, `resident_closed`, `resident_not_registered` | The handler certainly did not run; back off and retry. `NotRegistered` appears during a rolling upgrade, when the owner does not yet know the type, version or message name |
| `Timeout` | 504 | `resident_timeout` | The owner may have executed; the result is unknown |
| `Interrupted`, `ReplyUndeliverable` | 502 | `resident_interrupted`, `resident_reply_undeliverable` | The owner may have executed; the result is unknown |
| `TooLarge` | 413 | `resident_too_large` | The call or reply exceeds the declared byte limit |
| `Codec`, `Panic` | 500 | `resident_codec`, `resident_panic` | Codec failure or the handler panicked |

The `ResidentError` returned by `ctx.resident` converts with the same codes: `Closed`, `Unavailable` and `Busy` give 503, `NotRegistered` (the type is not declared locally, an assembly error) gives 500.

The framework never resends a call that may have executed; whether to retry is the business's decision based on idempotency. Outside HTTP use `class()`: `Unavailable`, `Busy`, `Superseded`, `Closed` and `NotRegistered` are `FailureClass::NotExecuted`, matching 503; `Timeout`, `Interrupted`, `ReplyUndeliverable` and `Panic` are `Indeterminate`; `Business` is the executed `Settled`, and `may_have_executed` is still true.

For `Activate` the `handle` did not run, `class()` comes from the business error's own `CallFailure`, and a business 503 is resent by `CallRetry`. `is_retryable()` and `may_have_executed()` have a single implementation in `CallFailure`; for `Activate` they also take the business error's answer, matching the `AppErr` produced by `?`. The framework's own automatic retries cover only `Unavailable` and `Busy`.

## Reference

- [`RESIDENT.md`](../../RESIDENT.md): placement, the takeover gate and fault-tolerance boundaries
- [`examples/resident-sql`](../../../examples/resident-sql/README.md): state in SQL, with the fence rejecting late writes from the predecessor
- [Event subscriptions](07-events.md): write WebSocket messages into the room before publishing an Event
