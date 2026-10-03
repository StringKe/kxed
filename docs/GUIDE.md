# kxed 上手教程

本文从空目录做出一个聊天后端 `chat-backend`：一个 binary 同时提供 HTTP 路由、WebSocket、后台任务、Cron 周期任务和有状态房间实体。每一节在同一个工程上加一种能力，抄到最后手里是一个跑得起来的进程。

代码全部走便利 facade `kxed`。应用只声明 `kxed` 一个依赖，Tokio、axum、serde 和 metrics 都从 facade 取用：类型和宏用 `use kxed::prelude::*;`，prelude 之外的名字用 `kxed::` 前缀，例如 `kxed::serde_json::json!`、`kxed::axum::http::StatusCode`。直接依赖 `kxed-core` 与 capability crate 的写法属于 plugin 作者，见 [`PLUGIN.md`](PLUGIN.md)。

本文回答「怎么做」。能力边界、状态机与容量合同在 [`MODEL.md`](MODEL.md)、[`SPEC.md`](SPEC.md) 与 [`RESIDENT.md`](RESIDENT.md)，本文只引用，不重复。

第 1 到第 8 节末尾都有可执行的验证命令。它们假设进程在另一个终端里用 `cargo run` 运行，`127.0.0.1` 的 `8080`、`9443`、`9444`、`7900`、`7901` 没有被别的程序占用。改完代码要重启进程再验证。

## 1. 起点

kxed 固定使用 Rust `1.98.0`。

```bash
cargo new chat-backend
cd chat-backend
```

`Cargo.toml` 只有一个依赖，完整内容是：

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2021"
rust-version = "1.98"

[dependencies]
kxed = "0.1"
```

在 kxed 仓库里联调时把版本号换成指向 `crates/kxed` 的 path 依赖，其余不变。官方插件通过 feature 选入，例如 `kxed = { version = "0.1", features = ["security", "session-memory"] }`；本教程一个 feature 都不需要。

`src/main.rs`：

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

`App::new()` 是组合根。它自动装配 Presence、Event、Task、Resident、runtime view、Mailbox 和 Transport，应用不注册这些。`run()` 启动进程，等待 SIGINT 或 SIGTERM，然后走完整的逆序退出路径。

零配置下 HTTP 监听 `127.0.0.1:8080`，业务 TCP 监听 `127.0.0.1:9443`，业务 UDP 监听 `127.0.0.1:9444`，内部 Fabric 监听 `127.0.0.1:7900/tcp` 与 `127.0.0.1:7901/udp`。后四个 listener 即使没有注册 handler 也会绑定，改端口见第 7 节。

`/healthz`、`/readyz` 和 `/metrics` 由框架保留，注册这三个路径会让启动失败。

`kxed::Result<T>` 是 `Result<T, Box<dyn std::error::Error + Send + Sync>>`，只给 `main` 用；它有意不进 prelude，handler 里的 `Result` 仍是标准库那个。

### 验证

```bash
cargo run
```

另开一个终端：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

预期输出：

```text
chat backend
ok
ready
```

## 2. HTTP 路由

HTTP 面就是普通 axum：`Router::route` 接受 axum 的 `MethodRouter`，handler 用 axum extractor，返回任何 `IntoResponse`。kxed 额外给两件东西：`AppCtx` 取 typed state 与 typed config，`AppErr` 表达带状态码的错误。

`AppCtx` 是 `FromRequestParts` extractor，可以出现在参数表的任何位置，只有消费 body 的 `Json` 必须放最后。

所有 handler（HTTP、WebSocket、业务 TCP、业务 UDP、Task、Event、Resident）与 `metrics_renderer` 都跑在同一批 Tokio worker 上，Fabric 的收发也在其中。future 每次 poll 内不得做阻塞 I/O、同步查库、长时间持锁或重 CPU 计算；这类工作交给 `PluginTasks::spawn_blocking`、`tokio::task::spawn_blocking`（`tokio::fs` 也建在它上面）或异步驱动。超时只能在 `.await` 处取消 future，抢占不了一次没有让出的 poll，阻塞的 handler 会让同一 worker 上的心跳、探针与其他连接一起变慢。

两种 `spawn_blocking` 停机时表现不同。`PluginTasks::spawn_blocking` 跑在框架自有的有界 worker 上，停机到期后框架不再等它，进程照常退出。`tokio::task::spawn_blocking` 与 `tokio::fs` 跑在 Tokio 阻塞线程池：卡在慢盘或挂起的网络卷上时，`App::run()` 返回后 `#[kxed::tokio::main]` 的 runtime 析构会一直等它们，这时再发 SIGTERM 或 SIGINT 也不会退出。用到它们的应用不用 `#[kxed::tokio::main]`，改为用 `kxed::tokio::runtime::Builder::new_multi_thread().enable_all().build()` 显式构建 runtime，`block_on` 跑完 App 之后调用 `runtime.shutdown_timeout(Duration::from_secs(5))`，阻塞线程最多再等 5 秒就被放弃。写法见 [SPEC 第 13 节](SPEC.md#13-生命周期) 与 [`examples/livecell-cluster`](../examples/livecell-cluster/src/main.rs)。

| `AppCtx` 方法 | 返回 | 用途 |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | 取 Plugin 通过 `PluginStart::provide` 装进 `AppState` 的 typed state。框架自带的有 `ConfigRepository` 和 `TaskService` |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | 解析一个 `ConfigSection`，缺省值来自 `T::defaults()`，解析结果按类型缓存 |
| `identity()` | `Option<Arc<Identity>>` | 当前路由 primary guard 的身份，没有认证 plugin 时恒为 `None` |
| `identity_for(guard)` | `Option<Arc<Identity>>` | 指定 guard 的身份，一次请求可同时带多个 guard 的身份 |
| `request_context()` | `Option<&RequestContext>` | request id、cancellation 与 request 级 state |

业务自己的 state 由 Plugin 提供，写法见 [`PLUGIN.md`](PLUGIN.md) 第 1 节；本教程不需要 Plugin。

| `AppErr` 构造 | HTTP 状态 |
|---|---|
| `AppErr::message(m)` | 500 |
| `AppErr::new(status, m)` | 由 `status` 指定 |
| `AppErr::from(reject)` | `Reject::Busy`/`Closed`/`PeerDead` 为 503（响应带 `Retry-After: 1`），`NoRoute` 为 404，`TooLarge` 为 413，`Encode` 为 500 |
| `AppErr::from(io_error)` | 500，响应体固定为 `internal error`，原文只写 `error` 级日志；同一 `ErrorKind` 全进程每 10 秒至多一条，字段 `suppressed` 是窗口内省略的条数 |
| `AppErr::from(config_error)` | 500，同上，按 `ConfigError` 变体限频；配置诊断含来源文件路径，handler 里 `ctx.config::<T>()?` 走这条 |

`AppErr::message` 与 `AppErr::new` 的 `m` 原样作为响应体发给客户端，调用方负责不放入路径、地址和内部错误文本。

`AppErr` 实现 `From<Reject>`，所以 handler 里对返回 `Result<_, Reject>` 的框架调用可以直接写 `?`。

新建 `src/web.rs`：

```rust
use kxed::axum::http::StatusCode;
use kxed::prelude::*;

/// 应用自己的 typed 配置：`NAMESPACE` 认领 `chat` 这一段，`defaults` 给出全部
/// 默认值，`validate` 在读取该 section 时判定取值区间。
#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct ChatConfig {
    pub(crate) max_text_bytes: usize,
}

impl ConfigSection for ChatConfig {
    const NAMESPACE: &'static str = "chat";

    fn defaults() -> kxed::serde_json::Value {
        kxed::serde_json::json!({ "max_text_bytes": 256 })
    }

    fn validate(&self) -> Result<(), kxed::ConfigError> {
        if (1..=4096).contains(&self.max_text_bytes) {
            Ok(())
        } else {
            Err(kxed::ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_text_bytes must be in 1..=4096".to_owned(),
            })
        }
    }
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct ConfigView {
    environment: String,
    max_text_bytes: usize,
}

pub(crate) async fn show_config(ctx: AppCtx) -> Result<Json<ConfigView>, AppErr> {
    let repository = ctx
        .state::<ConfigRepository>()
        .ok_or_else(|| AppErr::message("config repository is unavailable"))?;
    let chat = ctx.config::<ChatConfig>()?;
    Ok(Json(ConfigView {
        environment: repository.environment().to_owned(),
        max_text_bytes: chat.max_text_bytes,
    }))
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct EchoRequest {
    text: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct EchoResponse {
    text: String,
    bytes: usize,
}

pub(crate) async fn echo(
    ctx: AppCtx,
    Json(request): Json<EchoRequest>,
) -> Result<Json<EchoResponse>, AppErr> {
    let chat = ctx.config::<ChatConfig>()?;
    if request.text.len() > chat.max_text_bytes {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("text exceeds {} bytes", chat.max_text_bytes),
        ));
    }
    Ok(Json(EchoResponse {
        bytes: request.text.len(),
        text: request.text,
    }))
}
```

`Deserialize` 与 `Serialize` 来自 prelude，`#[serde(crate = "kxed::serde")]` 是必须的：应用没有直接依赖 serde，derive 生成的代码要通过 facade 找到它。

`src/main.rs` 顶部加模块声明，并把两条路由挂上去：

```rust
mod web;
```

```rust
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo));
        })
```

### 验证

```bash
curl --fail http://127.0.0.1:8080/config; echo
curl --fail -H 'content-type: application/json' -d '{"text":"one two"}' http://127.0.0.1:8080/echo; echo
TEXT=$(head -c 300 /dev/zero | tr '\0' x)
curl --silent --output /dev/null --write-out '%{http_code}\n' \
  -H 'content-type: application/json' -d "{\"text\":\"$TEXT\"}" http://127.0.0.1:8080/echo
```

预期输出：

```text
{"environment":"local","max_text_bytes":256}
{"text":"one two","bytes":7}
400
```

## 3. WebSocket

`App::ws(path, handler)` 在 HTTP listener 上注册一个 WebSocket 路由。handler 的签名是：

```text
Fn(Ws, ConnCtx) -> Future<Output = Result<(), AppErr>> + Send + 'static
```

`Ws` 是这条连接的读写句柄，`ConnCtx` 是同一条连接的可 clone 句柄，可以移进别的 task。连接固定在接入进程，不会为了多进程被转发。

同一路径上的非 upgrade GET 请求返回 `426 Upgrade Required`。没有配置 `server.websocket.bind` 时 WebSocket 走 HTTP 端口的 upgrade；配置之后已注册的 WebSocket 路由整体搬到那个专用 listener 上，HTTP 端口不再接受 upgrade。

| `Ws` 方法 | 说明 |
|---|---|
| `recv().await -> Result<Option<WsFrame>, AppErr>` | `None` 表示对端已离开，包括发 close 帧、不发 close 帧直接断开、RST，以及探活超时（`TimedOut`）或路由不可达，之后 handler 在下一个挂起点被取消，只能做同步收尾；进程关停时 handler 直接被停止，不保证先看到 `None`；Ping 与 Pong 由框架在后台应答并吞掉，handler 不在 `recv` 时也照常应答，前提是没有未取走的预读数据帧：收到数据帧后不再 `recv` 的 handler 不会应答其后的 Ping；断电或断网而没有发 FIN 的客户端按表后的连接存活上限断开，之后 `recv` 结束；超限、协议违规与非法 UTF-8 返回 400 的 `Err`，handler 用 `?` 传出时框架只记 DEBUG 日志，5xx 才记 ERROR（分级表见 `docs/SPEC.md` 第 14 节） |
| `WsFrame::json::<T>() -> Result<T, AppErr>` | 文本帧与二进制帧都按 JSON 解，失败是 400 |
| `send_text(impl Into<Utf8Bytes>) -> Result<(), Reject>` | 非阻塞试探，队列满返回 `Reject::Busy`；`String`、`&str` 与 Axum 的 `Utf8Bytes` 都可直接传入，不再重复 UTF-8 校验 |
| `send_bytes(Bytes) -> Result<(), Reject>` | 同上，二进制帧 |
| `send_text_wait(..).await -> Result<(), Reject>` | 唯一的等待型发送，等待窗口 1 秒并受连接终止收口 |
| `bind(Uid)` / `unbind()` | 把连接登记进 Presence，`push(uid, event)` 才找得到它 |
| `join(&str)` / `leave(&str)` | 进程内 topic 成员，`broadcast(topic, event)` 的投递面 |
| `close()` | 请求关闭连接 |
| `WsExt::send::<E: Event>(event)` | 把一个 typed Event 只发给这条连接 |
| `sink() -> &Arc<dyn ConnectionSink>` | 底层写入面，可 clone 后跨 task 持有 |

连接存活上限如下，handler 是否在 `recv` 都成立；WebSocket 与业务 TCP 只在对端静默消失时不同：

- 业务 TCP 对端静默消失且没有待确认出站数据：所有平台由 TCP keepalive 在约 60 秒内断开。
- WebSocket 对端静默消失：writer 空闲 15 秒写出的 Ping 成为待确认出站数据，keepalive 不再探测，改由下面的 `TCP_USER_TIMEOUT` 从首个 Ping 起算。Linux 上 `recv` 型 handler 约 75 秒断开，只推送的 handler 约 90 秒断开；macOS 上的时长未实测（UNKNOWN），取决于内核重传放弃，可能是数分钟级。
- handler 只推送、不再 `recv` 时，对端离开由出站 writer 发现。writer 空闲满 15 秒就检查一次：WebSocket 发送 Ping，对端已关闭或 close 握手已完成时写失败，约 30 秒内断开；业务 TCP 读取 socket 上待取的错误（RST 或 keepalive 超时），在错误出现后 15 秒内断开。
- 半关闭只对从不 `recv` 的只推送 handler 存在。`Tcp::recv` 读到 FIN 即结束连接，此后产生的回复被丢弃，协议需要「客户端发完请求再等回复」时，客户端不能先 `shutdown(Write)`。只推送的业务 TCP 连接在客户端正常关闭（FIN）后仍占着连接槽：handler 继续推送时，客户端已关闭的 socket 以 RST 回应，下一次写或空闲检查即结束连接；一直不推送时，要等客户端 FIN_WAIT_2 socket 被回收（Linux `tcp_fin_timeout` 默认 60 秒）后，下一次 keepalive 探测换来 RST，再经最多 15 秒空闲检查，Linux 客户端合计约 75 到 90 秒。客户端只 `shutdown(Write)` 而仍在读取时属于正常半关闭，连接一直保留。
- 框架写 socket 时 60 秒内写不进去（对端消失或不再读取）：所有平台都关闭连接，仍在线但长期不读的客户端同样会被断开。
- 数据已写进内核发送缓冲区但对端不再确认：Linux 与 Android 由 `TCP_USER_TIMEOUT` 在 60 秒内断开；其他平台（包括 macOS）要等下一次写触发上一条，或等内核重传超时放弃，通常是数分钟级。

`ConnectionSink` 由 `kxed-core` 拥有，`Ws::sink()` 是它唯一的来源。只依赖 `kxed-core` 的 plugin 通过 `WsRoutes::ws(path, handler)` 注册 WebSocket，那一侧的 handler 签名是 `Fn(Ws)`，没有 `ConnCtx`，写入面就从 `Ws::sink()` 取；两侧的差别见 [`PLUGIN.md`](PLUGIN.md) 第 6 节。

`ConnCtx` 提供 `send`、`send_text`、`send_bytes`、`push`、`broadcast`、`bind`、`join`、`leave`、`close`、`state` 和 `identity`。`push` 与 `broadcast` 会跨进程定位目标连接，`send*` 只写当前这条连接。WebSocket 与业务 TCP 的 `state` 都能取到 plugin 提供的 state；`identity` 来自 HTTP upgrade 上的认证，业务 TCP 没有认证层，恒为 `None`。UDP handler 用 `UdpCtx`，它提供 `reply`、`reply_bytes`、`bind`、`state`、`push` 和 `broadcast`，合同见 [`SPEC.md`](SPEC.md) 第 6.2 节。

新建 `src/ws.rs`：

```rust
use kxed::prelude::*;

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
struct Incoming {
    text: String,
}

/// `#[event]` 生成 `Event` 实现与 codec 注册；改动字段形状要显式写
/// `#[event(version = N)]` 抬升版本，否则滚动升级期新旧进程会互相错解。
#[event]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
}

/// 第一帧是 join，之后每一帧是一条消息。
pub(crate) async fn chat(mut socket: Ws, ctx: ConnCtx) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    let topic = format!("room:{}", join.room);
    socket.bind(Uid(Bytes::from(join.user.clone())))?;
    socket.join(&topic)?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        ctx.broadcast(
            &topic,
            ChatPosted {
                room: join.room.clone(),
                user: join.user.clone(),
                text: incoming.text,
            },
        )?;
    }
    Ok(())
}
```

`src/main.rs` 加模块声明：

```rust
mod ws;
```

`App` 的构建链在 `.routes(...)` 之后、`.run()` 之前插入两段。`App` 的每个 builder 方法都返回 `Self`，插在链上任何位置都等价：

```rust
        .ws("/ws", ws::chat)
        .events(|events| {
            events.register::<ws::ChatPosted>();
        })
```

`events.register::<T>()` 不是投递的前提，`broadcast` 不注册也能工作；它做的是启动期校验，把 codec 冲突、重复声明和版本不一致挡在启动前。

Event 发到 WebSocket 客户端时是一层固定信封：`{"kind":"<类型名>","body":{<字段>}}`。`kind` 取 `#[event]` 所在类型的名字。广播会投递给该 topic 上的每一条连接，包括发消息的那一条自己。

### 验证

不需要额外工具的部分：

```bash
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/ws
```

预期输出：

```text
426
```

完整往返需要一个 WebSocket 客户端，例如 `websocat`：

```bash
websocat ws://127.0.0.1:8080/ws
```

连上后逐行输入下面两行，每行回车发送一帧：

```text
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

预期收到两行：

```text
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello"}}
```

## 4. 后台任务

Task 是 kxed 唯一的后台工作模型：立即执行、定时执行、延时执行、周期执行和分布式计算都走它。声明用 `#[task]`，落在一个非泛型 struct 上。

**声明即注册**。`#[task]` 生成 `TaskSpec` 实现，并把一条 `TaskDeclaration` 提交进 inventory；`TaskPlugin` 启动时把 inventory 里的全部声明注册进 `TaskService`。`App` 上没有、也不需要 Task 注册调用。

| 参数 | 必填 | 取值 | 默认 |
|---|---|---|---|
| `mode` | 是 | `"normal"`、`"map"`、`"map_reduce"` | 无 |
| `error` | 是 | 错误类型，需 `Serialize + DeserializeOwned + Send + Sync` | 无 |
| `max_input` | 是 | usize，输入编码后的字节上限 | 无 |
| `max_result` | 是 | usize，结果编码后的字节上限 | 无 |
| `output` | `normal` 与 `map_reduce` 必填，`map` 禁止 | 输出类型 | 无。`map` 模式固定为 `MapReport` |
| `child` | `map` 与 `map_reduce` 必填，`normal` 禁止 | child Task 类型 | 无 |
| `kind` | 否 | u16 wire kind | 由 `module_path!()::类型名` 派生 |
| `version` | 否 | u32 | `1`，改动 payload 形状要显式抬升 |

`#[task]` 自动补 serde derive，不需要手写 `#[derive(Serialize, Deserialize)]`。

`kind` 派生值可能与另一条 `#[task]`、`#[dispatch]` 或 `#[resident]` 声明撞车。启动期的统一校验会拒绝启动，错误里给出两条冲突声明的完整标识和补救方式：给其中一条显式写 `kind = N`，取值必须大于 `31`。

宏在类型上生成四个方法，全部要求一个 `&TaskService`：

| 方法 | 触发 | 返回 |
|---|---|---|
| `submit(&service, options)` | 立即 | `Result<TaskHandle<Self>, TaskSubmitError>` |
| `submit_at(&service, when, options)` | 绝对时间 `SystemTime` | 同上 |
| `submit_after(&service, delay, options)` | 相对延时 `Duration`，`Duration::ZERO` 是错误 | 同上 |
| `schedule_cron(&service, schedule, options)` | 周期 | `Result<CronHandle<Self>, CronScheduleError>` |

`TaskService` 从 `AppCtx::state::<TaskService>()` 或 `Running::state::<TaskService>()` 取。

Task handler 通过 `context.app().state::<YourService>()` 读取业务 plugin 提供的服务，通过 `context.app().config::<YourConfig>()` 读取 typed config。Map 与 Reduce 使用 `context.task().app()`。这些依赖来自实际执行进程：增加实例后，每个实例使用自己的连接池和 service，业务 handler 无需改写。Task 不继承 HTTP request 或授权 identity；租户、账户等业务标识放入任务输入，并由 handler 校验和使用。审计操作者会随任务传递：在 HTTP handler 里提交的 Task 以提交者身份执行，handler 内的 `current_actor()` 与 `context.actor()` 都是提交者，审计列据此记录；Cron occurrence 以 `cron` 执行，没有操作者作用域的提交以 `system` 执行。

`TaskOptions::new(max_encoded_result_bytes)` 是唯一的构造入口，参数不得小于 `64`，也不得大于该 Task 声明的 `max_result`。可选项用链式方法追加：`with_timeout`、`with_deadline`（两者互斥）、`with_retry`、`with_idempotency_key`、`with_cancellation`、`with_affinity`。`with_retry` 的 `max_attempts > 1` 时必须同时给 `with_idempotency_key`，否则 `TaskOptions` 校验失败。

`TaskHandle<T>` 有四个方法：`id()` 返回 opaque `TaskId`，`status().await` 返回 `TaskStatus`，`result().await` 等到终态并返回 `Arc<TaskOutcome<T::Output, T::Error>>`，`cancel().await` 请求取消。Drop 一个 handle 不取消 Task。

| `TaskStatus` | 含义 |
|---|---|
| `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing` | 非终态 |
| `Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost` | 终态，`is_terminal()` 为真 |

`TaskOutcome` 的变体与终态一一对应：`Succeeded(O)`、`Failed(TaskFailure<E>)`、`Cancelled`、`DeadlineExceeded`、`Lost`。`TaskFailure::Business(E)` 是 handler 自己返回的 `Err`，其余变体是超时、panic、编解码、结果超限、重试耗尽和无可用 executor。

`status()` 不阻塞，返回当前状态的快照；`result()` 一直等到终态才返回。提交之后立刻调 `status()` 通常拿到 `Queued` 或 `Running`，用 `TaskStatus::is_terminal()` 判断是否已经结束。要让 HTTP 请求立即返回、调用方稍后再来查，就把 `handle.id()` 交给调用方，之后在 `TaskService` 上调 `lookup::<T>(id)` 重新拿回一个 typed handle。

下面的 `/digest` 走的是最直接的一种：提交后等结果，把结果直接写进响应。新建 `src/jobs.rs`：

```rust
use kxed::axum::http::StatusCode;
use kxed::prelude::*;

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 4096,
    max_result = 256
)]
pub(crate) struct WordCount {
    text: String,
}

impl NormalTask for WordCount {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u32, String>> {
        Box::pin(async move {
            u32::try_from(self.text.split_whitespace().count())
                .map_err(|_| "text has too many words".to_owned())
        })
    }
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct DigestRequest {
    text: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct DigestResponse {
    words: u32,
}

pub(crate) async fn digest(
    ctx: AppCtx,
    Json(request): Json<DigestRequest>,
) -> Result<Json<DigestResponse>, AppErr> {
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::message("TaskService is unavailable"))?;
    let options = TaskOptions::new(256).map_err(|error| AppErr::message(error.to_string()))?;
    let handle = WordCount { text: request.text }
        .submit(&service, options)
        .await
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    let outcome = handle
        .result()
        .await
        .map_err(|error| AppErr::message(error.to_string()))?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(words) => Ok(Json(DigestResponse { words: *words })),
        other => Err(AppErr::message(format!(
            "word count did not succeed: {:?}",
            other.status()
        ))),
    }
}
```

`src/main.rs` 加模块声明：

```rust
mod jobs;
```

路由闭包补上一条：

```rust
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest));
        })
```

本例使用默认持久 assembly，提交成功表示数据库已确认接纳，不表示 handler 已完成。通过 `tasks.storage.url` 和 `tasks.storage.namespace` 指定数据源，共享工作队列的实例使用相同配置；默认使用进程工作目录中的 SQLite 文件，不按进程数量切换后端。Normal、Map、MapReduce、延时和 Cron 使用同一套 API，重启可恢复未完成任务、图状态与计划游标，见 [Task 存储协议](../capabilities/task/STORAGE.md)。业务副作用仍需稳定业务键保证幂等。

### 验证

```bash
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

预期输出：

```text
{"words":3}
```

## 5. Cron

Cron 是 Task 的第四种 trigger，不是另一套机制：每个到期的 occurrence 创建一个新的 Task instance，走与 `submit` 完全相同的执行、重试和结果路径。

`CronSchedule::parse` 接受 5、6 或 7 个字段。5 字段是 `分 时 日 月 周`，6 字段在最前面多一个秒，7 字段在最后多一个年。`"0/5 * * * * *"` 是每 5 秒一次。

5 字段的星期沿用 crontab 编号：0 与 7 是周日，1 是周一，所以 `"0 9 * * 1-5"` 是工作日 UTC 9 点。日与周不能同时受限，`"0 0 1,15 * 1"` 会被拒绝，因为 crontab 对这种组合取「或」，而引擎取「且」；需要「或」时排两个计划。6 与 7 字段用 `cron` crate 原生编号：1 是周日，7 是周六，日与周同时受限时取「且」。写 `MON-FRI` 这类名称在三种写法里含义相同。

`schedule_cron` 需要一个已经启动的 `TaskService`，所以 `main` 不能直接调用 `App::run()`，改用 `App::supervise()`：它在启动之前注册 SIGINT 和 SIGTERM，全部 plugin ready 之后返回 `Supervised`。`Supervised` 可以当作 `Running` 使用，排程完成后调用 `wait()` 进入与 `run()` 相同的退出路径：收到信号或发生终局失败（任一 plugin 终局失败，或 Fabric 自有 task 失败，见 [SPEC 第 13 节](SPEC.md)）时停机，终局失败返回错误让进程非零退出，停机中再收到一次信号强制退出。启动期收到信号时启动回滚，`supervise()` 返回 `None`。

两个开关决定这个进程排不排、跑不跑：

| Config key | 环境变量 | 默认 | 关掉之后 |
|---|---|---|---|
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | 本进程停止扫描持久 Cron 与领取 Map/MapReduce root。Now、At、After 和 Cron 仍可提交，已接纳记录等待具有相应资格的进程处理 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | 本进程停止领取 Normal 任务和 Map child。其他 execution 实例从同一存储领取；暂时没有执行者时记录保留在数据库中 |

两个开关相互独立。持久 Normal 的 At/After 由 execution 实例按数据库到期时间领取，不依赖 scheduling。N=1 运行本教程的 Cron 时，两项都需要开启，分别负责生成 occurrence 和执行 Task。未安装存储的独立 TaskPlugin 使用内存调度，其资格与失败语义见 [Task 合同](SPEC.md)。

在 `src/jobs.rs` 末尾追加心跳 Task、排程入口和指标渲染：

```rust
use std::sync::atomic::{AtomicU64, Ordering};

static HEARTBEATS: AtomicU64 = AtomicU64::new(0);

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64
)]
pub(crate) struct Heartbeat;

impl NormalTask for Heartbeat {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            HEARTBEATS.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
    }
}

pub(crate) async fn schedule_heartbeat(running: &Running) -> kxed::Result<()> {
    let Some(service) = running.state::<TaskService>() else {
        return Err("TaskService is unavailable".into());
    };
    Heartbeat
        .schedule_cron(
            &service,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::new(64)?,
        )
        .await?;
    Ok(())
}

/// 自定义指标追加在框架 `/metrics` 输出之后，格式仍是 Prometheus text。
pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_heartbeats_total counter\nchat_heartbeats_total {}\n",
        HEARTBEATS.load(Ordering::Relaxed)
    )
}
```

`metrics_renderer` 的闭包在每次抓取时于 async worker 上同步调用，没有超时可以抢占它：只读内存里的计数，不做阻塞 I/O、查库或长时间持锁，否则抓取会占住一条 worker，Fabric 与其他业务 handler 共用同一批 worker，一起变慢。

排程失败不会被吞掉：`schedule_heartbeat` 返回 `Err` 时 `main` 先调用 `Supervised::shutdown()` 完成 drain，再返回这个错误。不能用 `?` 直接返回，隐式 Drop 只 spawn 收尾任务，`main` 返回后 runtime 随即销毁，drain 不会执行。框架不为失败的 occurrence 自动补偿，需要补偿的业务用 occurrence 作为幂等键自己决定。

到这一步 `src/main.rs` 的完整内容是：

```rust
mod jobs;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
    let runtime = RuntimeConfig::load()?;
    runtime.repository().section::<web::ChatConfig>()?;

    let app = App::new()
        .runtime_config(runtime)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest));
        })
        .ws("/ws", ws::chat)
        .events(|events| {
            events.register::<ws::ChatPosted>();
        })
        .metrics_renderer(jobs::render_metrics);
    let Some(app) = app.supervise().await? else {
        return Ok(());
    };

    if let Err(error) = jobs::schedule_heartbeat(&app).await {
        app.shutdown().await?;
        return Err(error);
    }
    app.wait().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

### 验证

```bash
sleep 7
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_heartbeats_total'
```

预期输出（计数随运行时长增长，至少为 `1`）：

```text
chat_heartbeats_total 2
```

## 6. Resident：有状态房间

聊天室需要一个「这个房间当前的消息数」这样的对象：调用要串行，状态要能从存储重建，全集群同一时刻只能有一个实例在改它。这就是 Resident。

`#[kxed::resident(...)]` 落在业务手写的 `impl Resident for Type { .. }` 块上，补齐块里没写的关联类型和常量。

| 参数 | 必填 | 说明 |
|---|---|---|
| `call`、`reply`、`error` | 是 | `Call`/`Reply` 需 `Serialize + DeserializeOwned`，`Error` 额外需要 `Clone` |
| `max_call`、`max_reply` | 是 | 编码后字节上限，上限是 `65024`（64 KiB 减去 512 字节帧头预留） |
| `namespace` | 否 | 默认取类型名。它是实体类别的唯一身份，也是默认 `KIND` 的唯一派生来源，改它等于换一类实体 |
| `tick` | 否 | humantime 字符串，例如 `tick = "5s"`；省略即不安排周期回调 |
| `idle` | 否 | humantime 字符串，`"0s"` 表示常驻直到迁移或退出；省略时改用进程级 `residents.idle_timeout`（默认 `5m`） |
| `version` | 否 | 默认 `1`；owner 侧版本对不上时调用方收到 `NotRegistered` |
| `kind` | 否 | 默认由 `namespace` 派生，冲突时显式指定 |

`activate` 是唯一的重建入口。框架不跨进程搬运内存：归属迁到别的进程时，旧 owner 以 `Relocated` 停用，新 owner 重跑一次 `activate`，业务在那里从自己的存储读回状态。`deactivate` 决定是否落盘，`ctx.fence()` 是一个单调递增的 64 位 token，供存储层做 `UPDATE ... SET fence = $fence ... WHERE fence <= $fence` 的乐观锁防脑裂；同一次激活内 fence 不变，相等必须放行，存储里的 fence 更大才说明已被接管。真实存储上 `activate` 要先做一次只写 fence 的条件更新再读回状态（例如带 `RETURNING` 的单条 `UPDATE`），否则前任的迟到写入仍会成功，或落在读与抬 fence 之间，都会在新 owner 下一次保存时被覆盖。

`tick` 与 `handle` 走同一条 actor loop，天然独占 `&mut self`，不会与调用并发，也只在当前 owner 上触发。第一次 tick 要等满一个间隔，进程被卡住后不补跑积压的 tick，tick 也不重置空闲计时。

新建 `src/rooms.rs`：

```rust
use kxed::axum::http::StatusCode;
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

#[derive(Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) enum RoomCall {
    Say(String),
    Snapshot,
}

#[derive(Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) enum RoomReply {
    Accepted { posts: u64 },
    Snapshot { posts: u64, last: String, unsaved: u64 },
}

#[kxed::resident(
    namespace = "chat.room",
    call = RoomCall,
    reply = RoomReply,
    error = String,
    max_call = 1024,
    max_reply = 1024,
    idle = "10m",
    tick = "5s",
)]
impl Resident for ChatRoom {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            let room = ctx.id().as_str().to_owned();
            let state = load(&room);
            Ok(ChatRoom {
                room,
                state,
                unsaved: 0,
            })
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: RoomCall,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<RoomReply, String>> {
        Box::pin(async move {
            match call {
                RoomCall::Say(text) => {
                    self.state.posts += 1;
                    self.state.last = text;
                    self.unsaved += 1;
                    Ok(RoomReply::Accepted {
                        posts: self.state.posts,
                    })
                }
                RoomCall::Snapshot => Ok(RoomReply::Snapshot {
                    posts: self.state.posts,
                    last: self.state.last.clone(),
                    unsaved: self.unsaved,
                }),
            }
        })
    }

    fn tick<'a>(&'a mut self, _ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self.unsaved > 0 {
                save(&self.room, &self.state);
                self.unsaved = 0;
            }
            Ok(())
        })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            save(&self.room, &self.state);
            self.unsaved = 0;
        })
    }
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct SayRequest {
    text: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct SayResponse {
    posts: u64,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct SnapshotResponse {
    posts: u64,
    last: String,
    unsaved: u64,
}

pub(crate) async fn say(
    Path(room): Path<String>,
    Json(request): Json<SayRequest>,
) -> Result<Json<SayResponse>, AppErr> {
    let reply = room_ref(&room)?
        .call(RoomCall::Say(request.text))
        .await
        .map_err(call_error)?;
    match reply {
        RoomReply::Accepted { posts } => Ok(Json(SayResponse { posts })),
        RoomReply::Snapshot { .. } => Err(AppErr::message("room returned an unexpected reply")),
    }
}

pub(crate) async fn snapshot(Path(room): Path<String>) -> Result<Json<SnapshotResponse>, AppErr> {
    let reply = room_ref(&room)?
        .call(RoomCall::Snapshot)
        .await
        .map_err(call_error)?;
    match reply {
        RoomReply::Snapshot {
            posts,
            last,
            unsaved,
        } => Ok(Json(SnapshotResponse {
            posts,
            last,
            unsaved,
        })),
        RoomReply::Accepted { .. } => Err(AppErr::message("room returned an unexpected reply")),
    }
}

fn room_ref(room: &str) -> Result<ResidentRef<ChatRoom>, AppErr> {
    let id = ResidentId::new(room)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    kxed::resident::<ChatRoom>(id)
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))
}

/// 503 只给确定没进 handler 的错误，调用方可以退避重试；owner 可能已执行的
/// `Timeout`、`Interrupted`、`ReplyUndeliverable` 映射成 504/502，调用方不能盲目重发。
fn call_error(error: ResidentCallError<String>) -> AppErr {
    let status = match error {
        ResidentCallError::Unavailable
        | ResidentCallError::Busy
        | ResidentCallError::Superseded
        | ResidentCallError::Closed => StatusCode::SERVICE_UNAVAILABLE,
        ResidentCallError::Timeout => StatusCode::GATEWAY_TIMEOUT,
        ResidentCallError::Interrupted | ResidentCallError::ReplyUndeliverable => {
            StatusCode::BAD_GATEWAY
        }
        ResidentCallError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    AppErr::new(status, error.to_string())
}
```

`src/main.rs` 加上 `mod rooms;`，路由闭包补上两条房间路由，成为最终形态。到这一步 `src/main.rs` 的完整内容是：

```rust
mod jobs;
mod rooms;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
    let runtime = RuntimeConfig::load()?;
    runtime.repository().section::<web::ChatConfig>()?;

    let app = App::new()
        .runtime_config(runtime)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say));
        })
        .ws("/ws", ws::chat)
        .events(|events| {
            events.register::<ws::ChatPosted>();
        })
        .metrics_renderer(jobs::render_metrics);
    let Some(app) = app.supervise().await? else {
        return Ok(());
    };

    if let Err(error) = jobs::schedule_heartbeat(&app).await {
        app.shutdown().await?;
        return Err(error);
    }
    app.wait().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

`kxed::resident::<R>(id)` 是 `ResidentRef::<R>::new(id)` 的自由函数形式，和 `#[kxed::resident]` 属性宏共用一个名字，不冲突。`ResidentRef` 不带生命周期，可以 clone、可以跨 await 持有。`call` 用 `residents.call_timeout`（默认 `5s`）作为截止时间，`call_until` 显式指定。

调用方不写重试循环。成员变化窗口里的 `Unavailable` 与 `Busy` 由 `residents.call_retry`（默认 3 次）在同一个调用 deadline 内吸收：重试次数没用完也不会为了重试而超时。

`N=1` 时候选集恒为本机：房间在第一次调用时本地激活，tick 在本进程触发。`N>1` 时同一份代码不变，每个 `(namespace, id)` 由放置视图上的 HRW 决定归属，只有 owner 进程激活它、只有 owner 触发它的 tick。放置只在参与进程看到同一份成员视图时有效：同意本机视图指纹的成员数低于 `fabric.placement.quorum` 时，激活与调用一律返回 `ResidentCallError::Unavailable`，框架不会为了可用性制造第二个 owner。

`Timeout`、`Interrupted` 与 `ReplyUndeliverable` 表示 owner 可能已经执行、结果未知，框架不重发，是否重试由业务按幂等性决定；`call_error` 因此把它们映射成 504 或 502，不和可以重试的 503 混在一起。完整的放置、接管门控与容错边界见 [`RESIDENT.md`](RESIDENT.md)。

到这一步工程的完整文件树：

```text
chat-backend/Cargo.toml
chat-backend/src/main.rs     App 组装、退出信号、GET /
chat-backend/src/web.rs      ChatConfig、GET /config、POST /echo
chat-backend/src/ws.rs       ChatPosted event、WS /ws
chat-backend/src/jobs.rs     WordCount 与 Heartbeat Task、POST /digest、Cron 排程、自定义指标
chat-backend/src/rooms.rs    ChatRoom Resident、GET /rooms/{room}、POST /rooms/{room}/say
```

### 验证

```bash
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed'
```

预期输出（`tick` 计数随运行时长增长，至少为 `1`）：

```text
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_resident_tick_total 3
kxed_placement_primed 1
```

`unsaved` 在 `tick` 落盘前大于 `0`，落盘后归零，所以上面先 `sleep 6` 越过一个 tick 间隔再读快照。

## 7. 配置

配置由 `ConfigLoader` 组装成不可变的 `ConfigRepository`。`ConfigSection` 给框架、官方插件和业务提供 typed namespace、默认值和启动期校验。

从低到高的覆盖优先级是固定的：

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> 进程环境里的 KXED__* 变量
-> ConfigLoader::with_override
```

默认环境是 `local`，`KXED_ENV` 选择环境目录名，`KXED_CONFIG_DIR` 选择配置目录（默认是工作目录下的 `config`）。文件路径就是 namespace：`config/server.toml` 是 `server`，`config/plugins/mail.toml` 是 `plugins.mail`。环境变量用双下划线表示层级，`KXED__SERVER__HTTP__BIND` 对应 `server.http.bind`。

非法取值、非 UTF-8 和未知 typed field 在解析该 section 时 fail closed。本教程在 `main` 里先 `RuntimeConfig::load()` 再 `section::<ChatConfig>()`，就是为了让 `chat` 这个 namespace 的错误发生在绑定任何 listener 之前。

这个工程用到的配置：

| Config key | 环境变量 | 默认 | 谁读它 |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP、WebSocket upgrade、`/healthz`、`/readyz`、`/metrics` |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443` | 业务 TCP listener，没有 handler 也会绑定 |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444` | 业务 UDP listener，没有 handler 也会绑定 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | 关掉后只保留三个运维 endpoint |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | 第 4 节的 Task handler |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | 第 5 节的 Cron timer |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | 第 6 节的房间实体是否落在本进程 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | `ResidentRef::call` 的默认截止时间 |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m` | 声明省略 `idle` 时的空闲回收时间 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` | 进程间 TCP |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` | 进程间 gossip UDP |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 | 逗号分隔的其他进程 gossip 地址 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1` | `seeds` 为空时必须是 `1`，非空时必须 `>= 2` |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | 本教程第 2 节的 `ChatConfig` |

声明了 `#[resident]` 的进程要求 `residents.hosting.enabled` 与 `tasks.execution.enabled` 同时为 `true`，两者矛盾时启动失败。要让某个进程只做房间的调用方，把 `residents.hosting.enabled` 显式设为 `false`。

改端口有两条等价路径。写 `config/server.toml`：

```toml
[http]
bind = "127.0.0.1:9000"
```

或者设环境变量，它的优先级高于文件：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

下面的验证与第 8 节都用默认端口，所以不要留下这个 `config/server.toml`。

### 验证

```bash
mkdir -p config
printf 'max_text_bytes = 64\n' > config/chat.toml
```

重启进程后：

```bash
curl --fail http://127.0.0.1:8080/config; echo
```

预期输出：

```text
{"environment":"local","max_text_bytes":64}
```

再用环境变量覆盖同一个 key 并重启进程：

```bash
KXED__CHAT__MAX_TEXT_BYTES=32 cargo run
```

```bash
curl --fail http://127.0.0.1:8080/config; echo
```

预期输出：

```text
{"environment":"local","max_text_bytes":32}
```

## 8. 跑多进程

同一个 binary 起两个进程只需要配置，不改代码。每个进程要有自己的五个监听地址，并通过 `fabric.seeds` 互相知道对方的 gossip 地址。

先 `cargo build` 一次，再开两个终端，避免两条 `cargo run` 争同一把 target 锁。两个终端都停在项目目录里，配置文件按工作目录解析。

两个进程必须显式使用同一 Task 数据源与 namespace。本机教程可在共享的 `config/tasks.toml` 中设置 `storage.url = "sqlite://tasks.sqlite?mode=rwc"` 和 `storage.namespace = "chat"`；跨主机使用双方均可访问的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey 数据源，并启用 `task-postgres`、`task-mysql`（TiDB 同样使用它）或 `task-redis` feature。Redis/Valkey 的持久化和运行要求见 [Task Redis 存储](../capabilities/task/REDIS.md)。进程数量不会替应用选择数据源，SQLite WAL 文件不能放在网络文件系统上。

进程 A：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__SERVER__TCP__BIND=127.0.0.1:9443 \
KXED__SERVER__UDP__BIND=127.0.0.1:9444 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7900 \
KXED__FABRIC__GOSSIP__BIND=127.0.0.1:7901 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__QUORUM=2 \
  cargo run
```

进程 B：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__SERVER__TCP__BIND=127.0.0.1:9543 \
KXED__SERVER__UDP__BIND=127.0.0.1:9544 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__GOSSIP__BIND=127.0.0.1:7911 \
KXED__FABRIC__SEEDS=127.0.0.1:7901 \
KXED__FABRIC__PLACEMENT__QUORUM=2 \
  cargo run
```

`fabric.placement.quorum` 在 `seeds` 非空时必须至少是 `2`。两进程部署设 `2` 没有放置容错：只起一个进程或任一进程失联，放置视图就是 degraded，房间调用返回 `Unavailable`。所以下面的房间验证要等两个进程都起来再做。N 进程部署设 `N/2 + 1`。持久 Cron 使用共享数据库协调，不依赖该 quorum。

跨机部署还要设 `KXED__FABRIC__CLUSTER__ADVERTISE` 与 `KXED__FABRIC__GOSSIP__ADVERTISE`，因为对端要用宣告地址回连，不能用 bind 地址。集群端口必须限制在可信私网，边界见 [`SECURITY.md`](../SECURITY.md)。

什么不变：

- handler、业务类型和应用结构完全相同，代码里没有节点身份，也没有选主。
- HTTP、WebSocket、业务 TCP 和业务 UDP 仍然是「谁收到谁执行」，不会为了多进程互相转发。`/echo` 打 8080 就在 A 上执行，打 8081 就在 B 上执行。
- WebSocket 连接固定在接入进程，`ChatPosted` 的广播由框架扇出到其他进程上加入了同一 topic 的连接。

什么变了：

- Task 提交到共享数据库后，由有 execution 资格的进程按可用容量自动领取；指定亲和键的任务再经框架路由到匹配执行面。
- Cron occurrence 的接纳和游标推进在同一数据库事务内提交。并发调度不会重复创建 occurrence，其 handler 可由不同进程执行；故障接管仍要求业务副作用幂等。
- 每个房间 `(chat.room, id)` 的归属由 HRW 决定，只有 owner 进程激活它、只有 owner 触发它的 tick。往 8081 打的房间请求会被透明地路由到 owner，业务看不到 `NodeId`。
- 放置视图 degraded 或 quorum 不成立时，房间调用返回 `Unavailable`。普通持久 Task 与 Cron 在共享数据库仍可访问时继续处理。
- 进程内的东西不共享。本教程 `src/rooms.rs` 里的 `STORE` 是进程内的 `HashMap`：房间归属迁移后，新 owner 的 `activate` 读的是它自己进程的空表。真实业务必须把它换成数据库，并用 `ctx.fence()` 做条件写。同样，进程内 cache 与 session store 在 N>1 下每个进程各存一份，跨进程不可见。

Livecell 这类有状态 page 是例外，但例外形式是 Pinned 归址加透明代理，不是 sticky session，见 [`LIVECELL.md`](LIVECELL.md) 第 8 节。

### 验证

两个进程都起来之后：

```bash
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

预期输出，两个端口读到同一个 owner 的同一份状态：

```text
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

停掉进程 B，等放置视图收敛（窗口由 `fabric.detector.*` 决定），再打进程 A：

```bash
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

预期输出，同意本机视图指纹的成员降到 1，低于 `quorum = 2`，房间调用 fail closed：

```text
503
```

## 9. 下一步读哪一份

| 接下来要做的事 | 读这一份 |
|---|---|
| 给应用加业务 state、数据库连接池、后台常驻 service 或自己的 HTTP 中间件 | [`PLUGIN.md`](PLUGIN.md)，Plugin 是唯一扩展点，第 1 节五分钟能跑通一个 |
| 把房间、账号这类实体放到真实存储上，理解接管门控、fence 与容错边界 | [`RESIDENT.md`](RESIDENT.md) |
| 在另一个进程算出结果并等它返回，按错误 code 决定能否重发 | [result-dispatch 示例](../examples/result-dispatch/README.md) |
| 给业务表加全文检索，把变更同步到检索引擎 | [search 示例](../examples/search/README.md)，引擎与配置见 [Search](../plugins/search/README.md) |
| 搞清楚框架给了什么、边界在哪、Task 与 Event 的生命周期差别 | [`MODEL.md`](MODEL.md) 是心智模型，[`SPEC.md`](SPEC.md) 是逐条产品行为 |
| 编写 CRUD 与关联页面 | [Fly 教程](FLY-GUIDE.md) 与 [Fly 合同](FLY.md) |
| 使用表格、字段、动作与面板组件 | [SDUI 合同](SDUI.md)，自定义字段与主题见 [扩展指南](LIVECELL-COMPONENT.md) |
| 部署到容器、EC2 或 Kubernetes | [`deploy/`](../deploy)，以及 [`README.md`](../README.md) 的「N=1、N>1 与部署 preset」 |
| 定容量、看性能门槛和当前证据 | [`BENCH.md`](BENCH.md) |

可运行的参考实现在 [`examples/full-backend`](../examples/full-backend/README.md)：它在一个 binary 里覆盖本教程的全部能力，另加业务 TCP、业务 UDP、Map 与 MapReduce、放置亲和的结算 Task，以及 Security、Session、Cache、SeaORM、Auth 官方插件；WebSocket uid 取自 JWT subject，推送、广播与重型 Task 入口要求 operator JWT。
