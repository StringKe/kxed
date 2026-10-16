# Resident: stateful rooms

This page writes a chat room Resident in two steps: first a room that only counts in memory, where calls run serially; then persistence and rebuilding, so state is restored from storage and only one instance in the whole cluster changes it at any moment.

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

Create `src/rooms.rs`; the room only counts in memory:

```rust
use kxed::prelude::*;

#[derive(Default)]
pub(crate) struct ChatRoom {
    posts: u64,
    last: String,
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
}

#[resident(name = "chat.room", idle = "10m")]
impl Resident for ChatRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(ChatRoom::default())
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.posts += 1;
        self.last = text;
        Ok(self.posts)
    }
}

#[handles]
impl Handles<Snapshot> for ChatRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, _ctx: &ResidentCtx) -> Result<RoomSnapshot, AppErr> {
        Ok(RoomSnapshot {
            posts: self.posts,
            last: self.last.clone(),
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
    let posts = ctx.resident::<ChatRoom>(room).call(Say(request.text)).await?;
    Ok(Json(SayResponse { posts }))
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(ctx.resident::<ChatRoom>(room).call(Snapshot).await?))
}
```

`src/main.rs`:

```rust
mod rooms;

use kxed::prelude::*;

#[kxed::main]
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

`#[resident(..)]` goes on `impl Resident for ChatRoom`, whose block contains `activate`; the second step adds `tick` and `deactivate`. Each message is a separate type with its own `impl Handles<Message>` marked `#[handles]`, which declares `Reply` and implements `handle`; leaving out `#[handles]` fails compilation. Calls to one room run one after another in one actor, and `handle` owns `&mut self` exclusively, so no locks are needed.

This version of the room starts counting from zero after 10 idle minutes or a process restart.

## Persistence and rebuild

The second step makes the room read its state back from storage in `activate`, persist it every 5 seconds in `tick`, and save once more in `deactivate` when it stops. `main.rs` stays the same.

The complete `src/rooms.rs`:

```rust
use kxed::prelude::*;
use kxed::resident::DeactivateReason;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// This guide uses an in-process table instead of real storage. It is not shared across processes; a real
/// business uses a database or other cluster-readable storage here, so `activate` can rebuild state on a new owner.
static STORE: LazyLock<Mutex<HashMap<String, Stored>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Default)]
struct RoomState {
    posts: u64,
    last: String,
}

#[derive(Default)]
struct Stored {
    fence: u64,
    state: RoomState,
}

/// Raises the fence to this activation's value before reading, so later writes from the previous owner no longer apply.
fn claim(room: &str, fence: u64) -> RoomState {
    let mut store = STORE.lock().expect("room store lock");
    let stored = store.entry(room.to_owned()).or_default();
    stored.fence = stored.fence.max(fence);
    stored.state.clone()
}

/// The SQL equivalent is `UPDATE .. SET fence = $fence .. WHERE fence <= $fence`; returns false when a larger fence blocks the write.
fn save(room: &str, fence: u64, state: &RoomState) -> bool {
    let mut store = STORE.lock().expect("room store lock");
    let stored = store.entry(room.to_owned()).or_default();
    if stored.fence > fence {
        return false;
    }
    stored.fence = fence;
    stored.state = state.clone();
    true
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

#[resident(name = "chat.room", idle = "10m", tick = "5s")]
impl Resident for ChatRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let room = ctx.id().as_str().to_owned();
        let state = claim(&room, ctx.fence());
        Ok(ChatRoom {
            room,
            state,
            unsaved: 0,
        })
    }

    async fn tick(&mut self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        if self.unsaved > 0 {
            if !save(&self.room, ctx.fence(), &self.state) {
                ctx.supersede();
            }
            self.unsaved = 0;
        }
        Ok(())
    }

    /// A blocked write means a new owner has taken over and its state wins, so this does not retry.
    async fn deactivate(&mut self, _reason: DeactivateReason, ctx: &ResidentCtx) {
        save(&self.room, ctx.fence(), &self.state);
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
    let posts = ctx.resident::<ChatRoom>(room).call(Say(request.text)).await?;
    Ok(Json(SayResponse { posts }))
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(ctx.resident::<ChatRoom>(room).call(Snapshot).await?))
}
```

Storage must reject late writes from the previous owner: `activate` first uses `claim` to raise the fence to this activation's value and then reads state, and the saves in `tick` and `deactivate` both carry the same `ctx.fence()` as a conditional write. When the `tick` write is blocked it calls `ctx.supersede()` to deactivate this activation; in `deactivate` ownership has already been handed over, so a blocked save is simply dropped. Keep the same conditions when `claim` and `save` become a database; the full SQL is in [`examples/resident-sql`](../../../examples/resident-sql/README.md), and the fence contract in [the lifecycle section of `RESIDENT.md`](../../RESIDENT.md#3-生命周期).

## Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed' | sort
```

Expected output (`<n>` is the `tick` count, which grows with uptime and is at least `1`):

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_placement_primed 1
kxed_resident_tick_total <n>
```

`unsaved` is greater than `0` before a `tick` persists the room and returns to zero afterwards, so the commands above `sleep 6` past one tick interval before reading the snapshot.

## Declaration parameters

This example writes only `name`, `idle` and `tick`; every other parameter has a default: `max_call` and `max_reply` default to the largest value the protocol allows and are written only to tighten them, and `error` defaults to the `E` of the `Result<Self, E>` that `async fn activate` returns, the same way `#[task]` reads its error type from the signature; with an application's own single-parameter alias `Result<Self>` it takes the error type inside the alias, and it is `AppErr` when the signature writes `Self::Error`. Every parameter and its range are in [the declaration section of `RESIDENT.md`](../../RESIDENT.md#2-声明).

`name` is the cross-process name of this kind of entity, and messages are identified by their type names. `#[resident]` and `#[handles]` have no `aliases`, and a rename after release takes one of two forms:

- When renaming the Resident type, keep the old name in `#[resident(name = "old-name")]`; changing `name` itself amounts to a different kind of entity.
- When renaming a message type, keep the old message name in its `#[handles(name = "OldTypeName")]`; otherwise peers that have not upgraded cannot find it and the call returns `ResidentCallError::NotRegistered`.

The rules are in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名). When adding a field to a message or reply, write `#[serde(default)]` on it so old and new processes interoperate; the compatibility rules are in [SPEC's payload encoding and compatibility](../../SPEC.md#710-载荷编码与兼容).

## Rebuild and tick

`activate` is the only rebuild entry point. The framework never moves memory when ownership moves to another process: the old owner deactivates with `Relocated` and calls `deactivate`, and the new owner runs `activate` again and reads state back from business storage; late writes from the previous owner are rejected by the fence conditional write in [Persistence and rebuild](#persistence-and-rebuild).

`tick` and every `handle` take turns in the same actor and own `&mut self` exclusively, so no locks are needed, and they fire only on the current owner. The first tick waits a full interval, and ticks missed while the process was stalled are not replayed; details are in [the periodic tick callback](../../RESIDENT.md#31-周期回调-tick).

## Calls and errors

Getting a handle with `ctx.resident::<ChatRoom>(room)` cannot fail, and it is written the same way on `AppCtx`, `TaskCtx`, `ResidentCtx` and `Ws`. The handle can be cloned and held across awaits. `call` returns the reply declared for that message directly, with `residents.call_timeout` as its deadline; `call_until(message, Duration)` gives an explicit wait measured from now (a relative duration, not a `SystemTime` instant), and `notify` delivers without waiting for a reply.

Callers write no retry loop: while membership changes and the owner is briefly unavailable or busy, the framework retries automatically within the same deadline. An HTTP handler writes `?` on the result directly:

- An empty or overlong room id returns 400 `resident_invalid_id` at call time.
- A framework error where the handler certainly did not run is 503 with `Retry-After: 1` and can be resent after backing off.
- When the owner may have executed and the result is unknown it is 502 or 504, and whether to resend is a business decision based on idempotency.
- A business error returned by `handle` reaches the client unchanged, with its own status code and code.

Outside HTTP, use `class()` to decide whether to resend. The status code, code and class of every error variant are in [the call semantics of `RESIDENT.md`](../../RESIDENT.md#4-调用语义), and the meaning of the three classes in [failure classes](../../GLOSSARY.md#失败分类).

At `N=1` a room activates in this process on its first call. At `N>1` the code stays the same and each room activates on only one owner process; when the cluster has fewer members than quorum, calls fail closed, see [Running several processes](10-cluster.md).

## Reference

- [`RESIDENT.md`](../../RESIDENT.md): declaration, placement, the takeover gate and fault-tolerance boundaries
- [`examples/resident-sql`](../../../examples/resident-sql/README.md): state in SQL, with the fence rejecting late writes from the predecessor
- [The game room in full-backend](../../../examples/full-backend/README.md#游戏房间resident-tick-与放置亲和): periodic sealing in `tick`, a settlement Task with placement affinity, and receipts deduplicated by `(fence, round)`
- [Event subscriptions](07-events.md): write WebSocket messages into the room before publishing an Event
