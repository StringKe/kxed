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

Create `src/rooms.rs`, the same as the complete code of the second step on the Resident page, [Persistence and rebuild](06-resident.md#persistence-and-rebuild):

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

The code is exactly the same as for one process; several processes need only configuration. Running this page on one machine needs only the "required settings" below, and everything else has defaults; terms such as seeds, quorum and degraded are in the [glossary's deployment and operations section](../../GLOSSARY.md#部署与运维).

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

After startup a process hosting Residents waits for the takeover gate to open (about 7.5 seconds); until then `/readyz` returns 503 with the reason line `reason: resident takeover pending`. Once both processes return 200 from `/readyz`, call the room directly:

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

## Required settings

| Setting | How this page sets it | When it is missing or wrong |
|---|---|---|
| `fabric.seeds` | Each process lists the other's gossip address. The gossip address defaults to the same IP as the cluster bind with the port plus 1, so on one machine only the cluster bind is needed | Without it each process runs as a single process; with a wrong address the processes never reach each other, the placement view is degraded and room calls return 503 |
| `fabric.placement.expected_nodes` | The number of processes in the cluster | Non-empty `seeds` without it fails startup |
| Shared Task storage (when the application has `#[task]`, Cron or `#[on(E, durable)]`) | Both processes point `tasks.storage.url` at the same data source with the same `tasks.storage.namespace`; when `tasks.storage.url` is unset, `seaorm-*` is enabled and `database.url` names an SQL database, the business database is used, see [`tasks.storage.url` in the configuration keys](../../CONFIGURATION.md#配置键) | Without such declarations, and with `tasks.storage.url` left at the default file or in-memory SQLite, the framework does not open Task storage and this setting has no effect; once it is open, a relative path or in-memory SQLite makes `TaskPlugin` refuse to start |
| Per-process listener addresses | Each process has its own HTTP bind and Fabric cluster bind; an application with business TCP or UDP listeners also gives each process its own `server.tcp.listeners.<name>.bind` and `server.udp.listeners.<name>.bind` | Both processes compete for one port and the one started later fails to bind |

Quorum is the majority derived from `expected_nodes`: 2 for 2 processes, 2 for 3 and 3 for 5. A two-process deployment has no placement fault tolerance: when either process is unreachable, room calls return 503. Scaling changes only the number of processes and `expected_nodes`. Durable Cron is coordinated through the shared database and does not depend on quorum. The derivation rules are in [derived defaults and key constraints](../../CONFIGURATION.md#推导默认值与键间约束).

## Shared Task storage

The rooms on this page declare no Task, but the commands point `tasks.storage.url` at an absolute-path SQLite file, so the framework opens Task storage anyway (`.within` uses it); once `#[task]` is added as in the [Task](04-tasks.md) page it starts running tasks. On one machine both processes open the same SQLite file: the commands above use the absolute path `sqlite://$PWD/tasks.sqlite?mode=rwc` and the same namespace `chat`.

A process configured with `fabric.seeds` fails startup with a relative path or in-memory SQLite. When one copy per process is really intended, list `task_storage` in `fabric.allow_process_local`; the rules are in the [scaling guide's process-local data rules](../../SCALING.md#进程内数据的判定).

Across hosts, use a PostgreSQL, MySQL, TiDB, Redis or Valkey data source reachable by both and enable the `task-postgres`, `task-mysql` (also used for TiDB) or `task-redis` feature. The requirements for Redis and Valkey are in [Task Redis storage](../../../capabilities/task/REDIS.md). SQLite WAL files cannot live on a network file system.

## What changes with several processes

What stays the same:

- Handlers, business types and application structure are identical; the code has no node identity and no leader election.
- HTTP, WebSocket, business TCP and business UDP run on the process that received the request and are never forwarded between processes.
- A WebSocket connection stays on the accepting process, and the framework fans a `broadcast` out to connections on other processes that joined the same topic.

What changes:

- Each room is active on one owner process only, and its ticks fire only on the owner; room requests sent to another process are forwarded to the owner transparently by the framework.
- When fewer members than quorum agree with the local view, room calls return 503 `resident_unavailable`; ordinary Tasks and Cron keep working while the shared database is reachable.
- Tasks are claimed by processes with the execution capability according to available capacity; the shared database guarantees each Cron occurrence is created only once, its handler may run on any process, and side effects must be idempotent.
- `#[on(E)]` runs once, only on the process that emitted, and `#[on(E, every_process)]` once on every process, see [Event subscriptions](07-events.md).
- Process-local data is not shared. After ownership moves, `STORE` in this example reads the new process's own empty table; a real business replaces it with a database and writes conditionally with `ctx.fence()`, see [`examples/resident-sql`](../../../examples/resident-sql/README.md).

When Session, Cache, rate limiting, authentication storage, Search or object storage fall back to in-process implementations, a process configured with `fabric.seeds` also fails startup; the shared option for each is in the [scaling guide](../../SCALING.md#进程内数据的判定). Stateful Livecell pages use Pinned addressing plus a transparent proxy, see [`LIVECELL.md`](../../LIVECELL.md) section 8.

## Redis backends and cross-machine deployment

To share Session, Cache and rate limiting, add `cluster-backends` to the kxed features in `Cargo.toml`, register `RedisPlugin`, set `redis.url`, and set `session.backend`, `cache.backend` and `security.rate_limit.backend` to `redis`; the default `memory` is in-process and does not change with the registered plugins.

Across machines, give every process the same `KXED__FABRIC__PSK` of at least 32 bytes; a Fabric endpoint that leaves loopback without a PSK fails startup. When the bind is `0.0.0.0` or behind NAT, also set the cluster and gossip advertise addresses. Restrict cluster ports to a private network; the boundaries are in [`SECURITY.md`](../../../SECURITY.md).

Concepts needed only for production, cross-machine deployment or troubleshooting:

| Concept | When you need it | See |
|---|---|---|
| `fabric.allow_process_local` | A kind of data really should be kept per process | [Scaling guide](../../SCALING.md#进程内数据的判定) |
| `fabric.psk` and advertise | Fabric endpoints leave loopback, bind to `0.0.0.0` or sit behind NAT | [Configuration reference](../../CONFIGURATION.md#最少配置), [Fabric key rotation](../../FABRIC-TRANSPORT.md#密钥轮换) |
| `ctx.fence()` | Resident state lives in external storage and late writes from the previous owner must be rejected | [`examples/resident-sql`](../../../examples/resident-sql/README.md) |
| `fabric.detector.*` | Tuning the window from a lost process to a converged placement view | [Configuration keys](../../CONFIGURATION.md#配置键) |
| degraded reasons and the live process limit | Troubleshooting 503 `resident_unavailable`, or a cluster beyond 32 live processes | [RESIDENT section 5.3](../../RESIDENT.md#53-租约与-degraded), [scaling guide](../../SCALING.md#扩容步骤) |
| HRW, takeover span, view fingerprint | Troubleshooting placement | [Framework internals](../../GLOSSARY.md#框架内部机制) |

## Reference

- [Scaling guide](../../SCALING.md): from one process to several
- [`RESIDENT.md`](../../RESIDENT.md): placement, the takeover gate and fault-tolerance boundaries
- [Fabric transport](../../FABRIC-TRANSPORT.md): cross-machine networking and PSK rotation
