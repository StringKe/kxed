# Running several processes

This page starts two processes from the same binary as one cluster, changing only configuration and no code; the room Resident has a single owner across both processes.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-cluster"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/rooms.rs`, the same as on the [Resident](06-resident.md) page:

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

Several processes need only configuration. Running this page on one machine needs only the "four required settings" below; everything else has defaults. Before running several processes, read seeds, expected_nodes, quorum, degraded, readiness, takeover settled and in-process admission in the [glossary's deployment and operations section](../../GLOSSARY.md#部署与运维).

## Verification

Run `cargo build` once first, then open two terminals, so the two `cargo run` commands do not fight over the same target lock. Keep both terminals in the project directory, because configuration files are resolved from the working directory. The two processes use Fabric ports 7920/7921 and 7910/7911 and stay off 7900/7901, which other kxed processes on the same host take by default when they join a cluster.

Process A:

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7920 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

Process B:

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__SEEDS=127.0.0.1:7921 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

A process hosting Residents returns 503 from `/readyz` with the reason line `reason: resident takeover pending` until the takeover gate opens for the first time. The gate waits about 7.5 seconds after startup (the takeover wait) before allowing new cold activations, so that an old owner that left before startup cannot still hold a room; once open it stays latched. Once both processes return 200 from `/readyz`, call the room directly:

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

Expected output; both ports read the same state from the same owner:

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

Stop process B with Ctrl-C in its terminal, wait for the placement view to converge (the window is set by `fabric.detector.*`), and call process A again:

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

Expected output: the live processes drop to 1, below `quorum = 2`, and the room call fails closed:

```text output
503
```

## The four required settings

| Setting | How this page sets it | When it is missing or wrong |
|---|---|---|
| `fabric.seeds` | Each process lists the other's gossip address. The gossip address defaults to the same IP as the cluster bind with the port plus 1, so on one machine only the cluster bind is needed | Without it each process runs as a single process; with a wrong address the process starts as a cluster member but never reaches the other, the placement view stays degraded and room calls return `Unavailable` |
| `fabric.placement.expected_nodes` | The number of processes in the cluster; the Resident placement quorum is derived from it | Non-empty `seeds` without it fails startup |
| Shared Task storage | Both processes point `tasks.storage.url` at the same data source with the same `tasks.storage.namespace` | A relative path or in-memory SQLite makes `TaskPlugin` refuse to start |
| Per-process listener addresses | Each process has its own HTTP bind and Fabric cluster bind; an application with business TCP or UDP listeners also gives each process its own `server.tcp.listeners.<name>.bind` and `server.udp.listeners.<name>.bind` | Both processes compete for one port and the one started later fails to bind |

The Resident placement quorum is derived from `expected_nodes` as `expected_nodes / 2 + 1`: 2 for 2 processes, 2 for 3, 3 for 4 and 3 for 5. Non-empty `seeds` without `expected_nodes` fails startup with `fabric.placement.expected_nodes is required when fabric.seeds is configured and fabric.placement.quorum is not`.

A two-process deployment has quorum 2 and no placement fault tolerance: with only one process running, or either process unreachable, the placement view is degraded and room calls return `Unavailable`. Scaling changes only two things, the number of processes and `expected_nodes`. Durable Cron is coordinated through the shared database and does not depend on this quorum.

## Shared Task storage

Both processes must explicitly use the same Task data source and namespace. On one machine both processes open the same SQLite file: the commands above give an absolute path with `KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc"` and the namespace with `KXED__TASKS__STORAGE__NAMESPACE=chat`.

The framework decides whether storage is shared from configuration alone: in a process configured with `fabric.seeds`, `TaskPlugin` refuses to start during build when `tasks.storage.url` is a relative path or in-memory SQLite. When one copy per process is really intended, list `task_storage` in `fabric.allow_process_local`, written as `KXED__FABRIC__ALLOW_PROCESS_LOCAL=task_storage` in the environment; every name this key accepts is listed in the [scaling guide's process-local data rules](../../SCALING.md#进程内数据的判定).

Across hosts, use a PostgreSQL, MySQL, TiDB, Redis or Valkey data source reachable by both and enable the `task-postgres`, `task-mysql` (also used for TiDB) or `task-redis` feature. Persistence and runtime requirements for Redis/Valkey are in [Task Redis storage](../../../capabilities/task/REDIS.md). The number of processes never chooses a data source for the application, and SQLite WAL files cannot live on a network file system.

## Behavior after startup

| Behavior | What happens |
|---|---|
| Takeover gate | After startup a process hosting Residents answers `/readyz` with 503 and the reason line `reason: resident takeover pending`; about 7.5 seconds after startup (the takeover wait) the gate opens, `/readyz` turns 200 and stays latched |
| Quorum and `Unavailable` | Quorum is `expected_nodes / 2 + 1`; when fewer members than quorum agree with the local view, the placement view is degraded and room calls fail closed with 503 `Unavailable` |
| HRW placement | Each room is active on one owner process only, and room requests sent to another process are forwarded to the owner transparently |
| Process-local data is not shared | An in-process `HashMap`, and Task storage, Session, Cache, rate limiting, authentication storage, Search and object storage that fall back to in-process implementations, each keep one copy per process; when started with seeds, any of these in-process implementations not acknowledged in `fabric.allow_process_local` fails startup |

What stays the same:

- Handlers, business types and application structure are identical; the code has no node identity and no leader election.
- HTTP, WebSocket, business TCP and business UDP still run where they are received and are never forwarded between processes.
- A WebSocket connection stays on the accepting process, and the framework fans a `broadcast` out to connections on other processes that joined the same topic.
- `#[on(E)]` runs once on every process, and `#[on(E, once)]` only on the process that emitted, see [Event subscriptions](07-events.md).

What changes:

- Tasks submitted to the shared database are claimed automatically by processes with the execution capability according to available capacity; tasks with an affinity key are routed by the framework to the matching execution surface.
- Admission of Cron occurrences and the advance of the cursor commit in the same database transaction. Concurrent scheduling never creates duplicate occurrences, and their handlers may run on different processes; failover still requires idempotent business side effects.
- The owner of each room `(chat.room, id)` is chosen by HRW, and only the owner activates it and fires its ticks. Room requests sent to 8081 are routed transparently to the owner, and the business never sees a `NodeId`.
- When the placement view is degraded or quorum does not hold, room calls return `Unavailable`. Ordinary durable Tasks and Cron keep working while the shared database is reachable.
- In-process things are not shared. `STORE` in `src/rooms.rs` is an in-process `HashMap`: after room ownership moves, the new owner's `activate` reads the empty table of its own process. A real business must replace it with a database and write conditionally with `ctx.fence()`; see [`examples/resident-sql`](../../../examples/resident-sql/README.md).
- `CachePlugin` and `SessionPlugin` fall back to in-process implementations without Redis, keeping one copy per process at N>1: a process configured with `fabric.seeds` fails to start that way. The shared option is in the next section.
- The in-process implementations of authentication storage, Search and object storage follow the same rule; the shared option for each is in the [scaling guide's process-local data rules](../../SCALING.md#进程内数据的判定).

Stateful Livecell pages are the exception, but the exception takes the form of Pinned addressing plus a transparent proxy, not sticky sessions; see [`LIVECELL.md`](../../LIVECELL.md) section 8.

## Redis backends and cross-machine deployment

To share Session, Cache and rate limiting, add `cache-redis` and `session-redis` to the features in `Cargo.toml` (or add `cluster-backends` once: it compiles the Redis backends of the enabled Session, Cache and rate limiting, plus Redis Task storage), register `RedisPlugin` and set `redis.url`; the default `auto` of `cache.backend` and `session.backend` then selects Redis.

When splitting per process is really intended, list `cache` and `session` in `fabric.allow_process_local`. A process that started alone and was joined to a cluster later only writes one warning and sets `kxed_cache_degraded` and `kxed_session_store_degraded` to 1.

On one machine every Fabric endpoint is on loopback, so no PSK is needed and the framework encrypts with the loopback default key. Across machines, give every process the same `KXED__FABRIC__PSK` of at least 32 bytes, since a missing PSK fails startup as soon as any bind or advertise address leaves loopback; set `KXED__FABRIC__CLUSTER__ADVERTISE` and `KXED__FABRIC__GOSSIP__ADVERTISE` only when the bind is `0.0.0.0` or behind NAT. Cluster ports should be restricted to a private network; the boundaries are in [`SECURITY.md`](../../../SECURITY.md).

Concepts needed only for production, cross-machine deployment or troubleshooting:

| Concept | When you need it | See |
|---|---|---|
| `fabric.allow_process_local` | A kind of data really should be kept per process | [Scaling guide](../../SCALING.md#进程内数据的判定) |
| `fabric.psk` and advertise | Fabric endpoints leave loopback, bind to `0.0.0.0` or sit behind NAT | [Configuration reference](../../CONFIGURATION.md#最少配置), [Fabric key rotation](../../FABRIC-TRANSPORT.md#密钥轮换) |
| `ctx.fence()` | Resident state lives in external storage and late writes from the previous owner must be rejected | [`examples/resident-sql`](../../../examples/resident-sql/README.md) |
| `fabric.detector.*` | Tuning the window from a lost process to a converged placement view | [Configuration keys](../../CONFIGURATION.md#配置键) |
| degraded reasons and the live process limit | Troubleshooting `Unavailable`, or a cluster beyond 32 live processes | [RESIDENT section 5.3](../../RESIDENT.md#53-租约与-degraded), [scaling guide](../../SCALING.md#扩容步骤) |
| HRW, takeover span, view fingerprint | Troubleshooting placement | [Framework internals](../../GLOSSARY.md#框架内部机制) |

## Reference

- [Scaling guide](../../SCALING.md): from one process to several
- [`RESIDENT.md`](../../RESIDENT.md): placement, the takeover gate and fault-tolerance boundaries
- [Fabric transport](../../FABRIC-TRANSPORT.md): cross-machine networking and PSK rotation
