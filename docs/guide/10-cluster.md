# 跑多进程

本篇用同一个 binary 起两个进程组成集群，只改配置，不改代码，房间 Resident 在两个进程间只有一个 owner。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-cluster"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/rooms.rs`，内容与 [Resident](06-resident.md) 篇相同：

```rust
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// 本教程用进程内的表替代真实存储：它不跨进程共享，真实业务这里是数据库或
/// 其他全集群可读的存储，`activate` 才能在新 owner 上真正重建状态。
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

/// 写入一条消息，reply 是写入后的消息数。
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

/// HTTP 与 WebSocket 共用的写入口，返回写入后的消息数。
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

`src/main.rs`：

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

多进程只需要配置。本机跑通本篇只需要下面「必须配的四项」，其余都有缺省值；跑多进程前先读 [术语表的部署与运维](../GLOSSARY.md#部署与运维) 里的 seeds、expected_nodes、quorum、degraded、readiness、takeover settled 与进程内承认。

## 验证

先 `cargo build` 一次，再开两个终端，避免两条 `cargo run` 争同一把 target 锁。两个终端都停在项目目录里，配置文件按工作目录解析。两个进程的 Fabric 端口用 7920/7921 与 7910/7911，避开同机其他 kxed 进程组网时缺省占用的 7900/7901。

进程 A：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7920 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

进程 B：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__SEEDS=127.0.0.1:7921 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

承载 Resident 的进程在接管门控第一次放行之前，`/readyz` 返回 503，原因行是 `reason: resident takeover pending`。门控在启动后约 7.5 秒（接管等待）才放行新的冷激活，防止启动前已离开的旧 owner 仍持有房间；放行一次后锁存。两个进程的 `/readyz` 都返回 200 之后，直接调用房间：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

预期输出，两个端口读到同一个 owner 的同一份状态：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

在进程 B 的终端按 Ctrl-C 停掉它，等放置视图收敛（窗口由 `fabric.detector.*` 决定），再打进程 A：

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

预期输出，在线进程降到 1，低于 `quorum = 2`，房间调用 fail closed：

```text output
503
```

## 必须配的四项

| 配置 | 本篇怎么设 | 不设或设错的结果 |
|---|---|---|
| `fabric.seeds` | 每个进程写对方的 gossip 地址。gossip 地址缺省取 cluster bind 的同一 IP、端口加 1，所以本机只需要给 cluster bind | 不设时两个进程各自按单进程运行；地址写错时进程按集群启动却连不上对方，放置视图 degraded，房间调用返回 `Unavailable` |
| `fabric.placement.expected_nodes` | 写集群里的进程数，Resident 放置的 quorum 由它推出 | `seeds` 非空却没给它时启动失败 |
| 共享 Task 存储 | 两个进程的 `tasks.storage.url` 指向同一个数据源，`tasks.storage.namespace` 相同 | 相对路径或内存 SQLite 让 `TaskPlugin` 拒绝启动 |
| 各进程的监听地址 | 每个进程一个 HTTP bind 与一个 Fabric cluster bind；注册了业务 TCP 或 UDP 监听的应用，再给每个进程各配 `server.tcp.listeners.<name>.bind`、`server.udp.listeners.<name>.bind` | 两个进程争同一端口，后启动的绑定失败 |

Resident 放置的 quorum 由 `expected_nodes` 推出：`expected_nodes / 2 + 1`，2 个进程是 2，3 个是 2，4 个是 3，5 个是 3。`seeds` 非空却没给 `expected_nodes` 时启动失败，报 `fabric.placement.expected_nodes is required when fabric.seeds is configured and fabric.placement.quorum is not`。

两进程部署的 quorum 是 2，没有放置容错：只起一个进程或任一进程失联，放置视图就是 degraded，房间调用返回 `Unavailable`。扩缩容时只改进程数与 `expected_nodes` 两处。持久 Cron 使用共享数据库协调，不依赖该 quorum。

## 共享 Task 存储

两个进程必须显式使用同一 Task 数据源与 namespace。本机让两个进程打开同一个 SQLite 文件：上面的命令用 `KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc"` 给出绝对路径，用 `KXED__TASKS__STORAGE__NAMESPACE=chat` 给出 namespace。

框架只看配置判断存储是否共享：配置了 `fabric.seeds` 的进程，`tasks.storage.url` 是相对路径或内存 SQLite 时，`TaskPlugin` 在 build 阶段拒绝启动。确实要每个进程一份时在 `fabric.allow_process_local` 里列出 `task_storage`，环境变量写 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=task_storage`；这个键可承认的全部名字见 [扩容指南的进程内数据的判定](../SCALING.md#进程内数据的判定)。

跨主机使用双方均可访问的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey 数据源，并启用 `task-postgres`、`task-mysql`（TiDB 同样使用它）或 `task-redis` feature。Redis/Valkey 的持久化和运行要求见 [Task Redis 存储](../../capabilities/task/REDIS.md)。进程数量不会替应用选择数据源，SQLite WAL 文件不能放在网络文件系统上。

## 启动后的行为

| 行为 | 表现 |
|---|---|
| 接管门控 | 承载 Resident 的进程启动后 `/readyz` 先返回 503，原因行 `reason: resident takeover pending`，启动后约 7.5 秒（接管等待）放行，变成 200 并锁存 |
| quorum 与 `Unavailable` | quorum 取 `expected_nodes / 2 + 1`；同意本机视图的成员不足 quorum 时放置视图 degraded，房间调用 fail closed，返回 503 `Unavailable` |
| HRW 放置 | 每个房间只在一个 owner 进程上激活，打到其他进程的房间请求透明转发给 owner |
| 进程内数据不共享 | 进程内 `HashMap`，以及落到进程内实现的 Task 存储、Session、Cache、限流、认证存储、Search 与对象存储各存一份；带 seeds 启动时，这些进程内实现没有在 `fabric.allow_process_local` 承认的让启动失败 |

什么不变：

- handler、业务类型和应用结构完全相同，代码里没有节点身份，也没有选主。
- HTTP、WebSocket、业务 TCP 和业务 UDP 仍然是「谁收到谁执行」，不会为了多进程互相转发。
- WebSocket 连接固定在接入进程，`broadcast` 由框架扇出到其他进程上加入了同一 topic 的连接。
- `#[on(E)]` 在每个进程各执行一次，`#[on(E, once)]` 只在 emit 所在的进程执行，见 [Event 订阅](07-events.md)。

什么变了：

- Task 提交到共享数据库后，由有 execution 资格的进程按可用容量自动领取；指定亲和键的任务再经框架路由到匹配执行面。
- Cron occurrence 的接纳和游标推进在同一数据库事务内提交。并发调度不会重复创建 occurrence，其 handler 可由不同进程执行；故障接管仍要求业务副作用幂等。
- 每个房间 `(chat.room, id)` 的归属由 HRW 决定，只有 owner 进程激活它、只有 owner 触发它的 tick。往 8081 打的房间请求会被透明地路由到 owner，业务看不到 `NodeId`。
- 放置视图 degraded 或 quorum 不成立时，房间调用返回 `Unavailable`。普通持久 Task 与 Cron 在共享数据库仍可访问时继续处理。
- 进程内的东西不共享。`src/rooms.rs` 里的 `STORE` 是进程内的 `HashMap`：房间归属迁移后，新 owner 的 `activate` 读的是它自己进程的空表。真实业务必须把它换成数据库，并用 `ctx.fence()` 做条件写，写法见 [`examples/resident-sql`](../../examples/resident-sql/README.md)。
- `CachePlugin` 与 `SessionPlugin` 没有 Redis 时落到进程内实现，N>1 下每个进程各存一份：配置了 `fabric.seeds` 的进程这样启动会失败。共享做法见下一节。
- 认证存储、Search 与对象存储的进程内实现同样按这条规则判定，各项的共享做法见 [扩容指南的进程内数据的判定](../SCALING.md#进程内数据的判定)。

Livecell 这类有状态 page 是例外，但例外形式是 Pinned 归址加透明代理，不是 sticky session，见 [`LIVECELL.md`](../LIVECELL.md) 第 8 节。

## Redis 后端与跨机部署

Session、Cache 与限流要共享时，`Cargo.toml` 的 features 加上 `cache-redis`、`session-redis`（或一次加 `cluster-backends`：它给已启用的 Session、Cache 与限流编入 Redis 后端，并编入 Task 的 Redis 存储），注册 `RedisPlugin` 并设 `redis.url`，`cache.backend` 与 `session.backend` 的缺省值 `auto` 就自动选 Redis。

确实要按进程分裂时在 `fabric.allow_process_local` 里列出 `cache`、`session`。单进程启动后才被加入集群的进程只写一次 warn，并把 `kxed_cache_degraded`、`kxed_session_store_degraded` 置 1。

本机的 Fabric 端点都在回环上，不需要配 PSK，框架用回环默认 key 加密。跨机部署时每个进程加同一个至少 32 字节的 `KXED__FABRIC__PSK`，任一 bind 或 advertise 离开回环时缺 PSK 会启动失败；bind 是 `0.0.0.0` 或经过 NAT 时再设 `KXED__FABRIC__CLUSTER__ADVERTISE` 与 `KXED__FABRIC__GOSSIP__ADVERTISE`。集群端口建议限制在私网里，边界见 [`SECURITY.md`](../../SECURITY.md)。

上线、跨机部署或排查时才需要的概念：

| 概念 | 何时需要 | 见 |
|---|---|---|
| `fabric.allow_process_local` | 确实要让某类数据按进程各存一份 | [扩容指南](../SCALING.md#进程内数据的判定) |
| `fabric.psk` 与 advertise | Fabric 端点离开回环、bind 是 `0.0.0.0` 或经过 NAT | [配置参考](../CONFIGURATION.md#最少配置)、[Fabric 密钥轮换](../FABRIC-TRANSPORT.md#密钥轮换) |
| `ctx.fence()` | Resident 状态落在外部存储，要挡住前任 owner 的迟到写入 | [`examples/resident-sql`](../../examples/resident-sql/README.md) |
| `fabric.detector.*` | 调整进程失联到放置视图收敛的窗口 | [配置参考的配置键](../CONFIGURATION.md#配置键) |
| degraded 原因与活进程上限 | 排查 `Unavailable`，或集群超过 32 个活进程 | [RESIDENT 第 5.3 节](../RESIDENT.md#53-租约与-degraded)、[扩容指南](../SCALING.md#扩容步骤) |
| HRW、接管跨度、视图指纹 | 排查放置问题 | [框架内部机制](../GLOSSARY.md#框架内部机制) |

## 参考

- [扩容指南](../SCALING.md)：从一个进程扩到多个进程
- [`RESIDENT.md`](../RESIDENT.md)：放置、接管门控与容错边界
- [Fabric 传输](../FABRIC-TRANSPORT.md)：跨机组网与 PSK 轮换
