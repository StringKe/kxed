# WebSocket

本篇写一个聊天 WebSocket：第一帧加入房间，之后每条消息广播给房间里的全部连接。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-websocket"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/ws.rs`：

```rust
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
}

/// 第一帧是 join，之后每一帧是一条消息。
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    let topic = format!("room:{}", join.room);
    socket.bind(join.user.as_str())?;
    socket.join(&topic)?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let event = ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
        };
        if let Err(error) = socket.broadcast(&topic, event).await {
            kxed::tracing::warn!(%error, %topic, "room broadcast was rejected by every target");
        }
    }
    Ok(())
}
```

`src/main.rs`：

```rust
mod ws;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

`App::ws(path, handler)` 在 HTTP listener 上注册一个 WebSocket 路由，handler 是 `async fn(Ws) -> Result<(), AppErr>`。`Ws` 是这条连接的读写句柄，要在别的 task 里写这条连接时 clone `sink()` 带过去。连接固定在接入进程，不会为了多进程被转发。

`#[event]` 自动补 serde derive，`ChatPosted` 不需要在 `App` 上注册：声明经 inventory 登记，启动时统一校验，两个 Event 重名会让启动失败。`bind` 接受 `&str`、`String` 或 `kxed::net::Uid`。

本篇为了演示让客户端在第一帧自报 `user`，任何客户端都能借此冒领别人的 uid、收到发给他的 `push`。真实应用只从认证身份取 uid：`socket.bind(socket.require_identity().await?.uid())?`，uid 带 guard，撤销凭据时框架能按它断开连接，认证写法见 [认证教程](13-auth.md)，完整做法见 [full-backend 示例的安全边界](../../examples/full-backend/README.md#安全边界)。

## 验证

不需要额外工具的部分：同一路径上的非 upgrade GET 请求返回 `426 Upgrade Required`。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/ws
```

预期输出：

```text output
426
```

完整往返需要一个 WebSocket 客户端，例如 `websocat`：

```bash exec
websocat ws://127.0.0.1:8080/ws
```

连上后逐行输入下面两行，每行回车发送一帧：

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

预期收到两行：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello"},"topic":"room:lobby"}
```

## Ws 的方法

没有配置 `server.websocket.bind` 时 WebSocket 走 HTTP 端口的 upgrade；配置之后已注册的 WebSocket 路由整体搬到那个专用 listener 上，HTTP 端口不再接受 upgrade。

| `Ws` 方法 | 说明 |
|---|---|
| `recv().await -> Result<Option<WsFrame>, AppErr>` | 读下一帧；`None` 表示对端已离开，坏帧返回 400 的 `Err`，超限消息以 1009 关闭连接，细节见表后 |
| `WsFrame::json::<T>() -> Result<T, AppErr>` | 文本帧与二进制帧都按 JSON 解，失败是 400 |
| `send_text(impl Into<Utf8Bytes>) -> Result<(), Reject>` | 非阻塞试探，队列满返回 `Reject::Busy`；`String`、`&str` 与 Axum 的 `Utf8Bytes` 都可直接传入，不再重复 UTF-8 校验 |
| `send_bytes(Bytes) -> Result<(), Reject>` | 同上，二进制帧 |
| `send_text_wait(..).await -> Result<(), Reject>` | 唯一的等待型发送，等待窗口 1 秒并受连接终止收口 |
| `bind(uid)` / `unbind()` | 把连接登记进 Presence，`push(uid, event)` 才找得到它；`uid` 可以是 `&str`、`String` 或 `Uid`，登录用户写 `identity.uid()` |
| `join(&str)` / `leave(&str)` | 进程内 topic 成员，`broadcast(topic, event)` 的投递面；`join` 是服务端直接加入，不经频道规则 |
| `join_with(&str, &meta)` | 加入 topic 并以已绑定的 uid 和 JSON 元数据登记为成员，同 topic 的 presence 订阅者收到加入与离开，见下文 [presence channel](#presence-channel) |
| `subscribe(&str).await?` | 按 `App::channel` 的规则判定后加入 topic，见下文 [频道与浏览器客户端](#频道与浏览器客户端) |
| `filter_outbound(\|topic, frame\| ..)?` | topic 广播写进这条连接前按接收方改写或丢弃，见 [推送与广播](#推送与广播) |
| `connection_id()` | 本进程内的连接标识，传给 `broadcast(..).except(..)` |
| `client_ip() -> Option<IpAddr>` | 握手请求的 `ClientIp`，与 HTTP handler 同一结论，见 [客户端 IP](15-tls-grpc.md#客户端-ip) |
| `close()` | 请求关闭连接 |
| `send(event)` | 把一个 typed Event 只发给这条连接 |
| `sink() -> &Arc<dyn ConnectionSink>` | 底层写入面，可 clone 后跨 task 持有 |
| `identity()` / `identity_of(guard)` | HTTP upgrade 请求上 primary guard 或指定 guard 认证出的身份，没有认证 plugin 时为 `None`；这是升级时的快照，连接上不复查，判断是否仍登录用下一行的 `require_identity` |
| `require_identity().await?` / `require_identity_of(guard).await?` | 必须已登录时用：没有身份，或升级之后已登出、被撤销、已过期，返回 401 `unauthorized`；认证存储暂时不可用返回 503 `authentication_unavailable`。缺省每次调用复查身份并记录活动，成本见 [认证合同的撤销与活动](../AUTH.md#撤销与活动) |
| `require_role(role).await?` / `require_permission(permission).await?` | 按角色或权限放行：缺少返回 403 `forbidden`，没有身份或升级后登出、撤销返回 401，复查的节奏与 `require_identity` 相同，见 [认证教程的角色与权限](13-auth.md#角色与权限) |
| `revalidate_every(interval)` | 给这条连接的身份复查定间隔，登出、撤销与授权变更最迟在下一个间隔生效；间隔内的检查方式与取值约束见 [认证合同的撤销与活动](../AUTH.md#撤销与活动)；不调用时每次检查都复查 |
| `is_identity_unavailable()` / `is_identity_unavailable_of(guard)` | upgrade 时该 guard 的认证存储不可用，身份缺席不代表未登录 |

`Ws` 和其他上下文一样直接调用 `state`、`require_state`、`config`、`app()`，以及 `submit`、`emit`、`resident`、`push` 与 `broadcast`，全部入口见 [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览)。

聊天、实时协作这类消息很密的连接，进入循环之前定一次复查间隔，循环里照常对每条消息检查：

<!-- 不编译：只示意写法，handle 由应用定义 -->
```rust,ignore
socket.revalidate_every(std::time::Duration::from_secs(1));
while let Some(frame) = socket.recv().await? {
    socket.require_role("member").await?;
    handle(&socket, frame).await?;
}
```

1 秒与 SSE、Livecell 服务端推送的复查节奏相同。

`recv` 的结束与错误：

- `None` 表示对端已离开：发 close 帧、不发 close 帧直接断开、RST、探活超时（`TimedOut`）或路由不可达。之后 handler 在下一个挂起点被取消，只能做同步收尾。
- 进程关停时 handler 直接被停止，不保证先看到 `None`。
- 断电或断网而没有发 FIN 的客户端按下文的连接存活上限断开，之后 `recv` 结束。
- Ping 与 Pong 由框架在后台应答并吞掉，handler 不在 `recv` 时也照常应答。前提是没有未取走的预读数据帧：收到数据帧后不再 `recv` 的 handler 不会应答其后的 Ping。
- 超过 64 KiB 的消息（分片按重组后的总长计）不会交给 handler，连接以 close code 1009（reason `message_too_big`）关闭，`recv` 不再返回这条消息；同进程的其他连接不受影响。
- 协议违规与非法 UTF-8 返回 400 的 `Err`。handler 用 `?` 传出时框架只记 DEBUG 日志，5xx 才记 ERROR，分级表见 [SPEC 第 14 节](../SPEC.md#14-可观测性)。

handler 返回 `Err` 即关闭连接：框架发出不带关闭码与原因的 close 帧，错误只进日志，客户端看到的与正常关闭相同。单条坏消息不该断开连接时，自己 `match` 解析结果并回报，不用 `?` 传出：

<!-- 不编译：只示意错误处理，ChatIn 与 handle 由应用定义 -->
```rust,ignore
while let Some(frame) = ws.recv().await? {
    match frame.json::<ChatIn>() {
        Ok(message) => handle(&ws, message).await?,
        Err(error) => ws.send_text(kxed::serde_json::json!({ "error": error.code() }).to_string())?,
    }
}
```

框架已经提供首帧与读空闲期限，handler 不需要自己给 `recv` 套超时，期限与断开时机见本篇的 [连接存活](#连接存活)。

`ConnectionSink` 由 `kxed-core` 拥有，`Ws::sink()` 是它唯一的来源。只依赖 `kxed-core` 的 plugin 通过 `WsRoutes::ws(path, handler)` 注册 WebSocket，handler 签名同样是 `Fn(Ws)`，差别见 [`PLUGIN.md` 第 6 节](../PLUGIN.md#6-注册-websocket-handler)。

## 推送与广播

`push(uid, event)` 与 `broadcast(topic, event)` 会跨进程定位目标连接，`send*` 只写当前这条连接。广播会投递给该 topic 上的每一条连接，包括发消息的那一条自己。发送者已经在本地更新界面时写 `.except(socket.connection_id())` 跳过自己的连接：

<!-- 不编译：只示意调用，topic 与 ChatPosted 由应用定义 -->
```rust,ignore
socket.broadcast(&topic, ChatPosted { .. }).except(socket.connection_id()).await?;
```

`connection_id()` 只在本进程有效，不发给客户端；排除只作用于发起广播的进程上的扇出，发送者的连接总在这个进程上。

`broadcast` 与 `push`、`emit` 一样写 `.await?`，`.await` 时投递，不等远端确认，返回 `Result<(), BroadcastError>`，与 `emit` 同一口径：本机任一连接或任一远程进程接纳就返回 `Ok`，本机没有连接、也没有活远程进程时没有投递对象，同样返回 `Ok`。N>1 时 `broadcast` 不看对端有没有成员，向每个活远程进程各发一帧，所以房间里没有人时，对端全部拒收（session 队列满、帧超限、对端断连）也会返回 `Rejected(reject)`，分类、code 与状态码同内层 `Reject`，HTTP handler 里直接 `?` 即可。

`Rejected` 不表示房间没人，要判断有没有人在线用 `topic_members` 或 `is_online`。一部分成员被拒（例如某条连接的发送队列满）时仍返回 `Ok`，被拒的部分计入 `kxed_topic_partial_busy_total` 并限频写 warn，由告警 `KxedTopicPartialDeliveryFailing` 报出。

broadcast 是尽力投递，不要用 `CallRetry` 或让客户端重发整个请求，否则已收到的连接会再收一次。

同一条广播要因接收方而异时（对 Phoenix `intercept`），在 handler 里写 `socket.filter_outbound(|topic, frame| ..)?`：`frame` 是带 `topic` 的 JSON 信封，返回 `Some(WsFrame::Text(..))` 写出改写后的内容，返回 `None` 不发给这条连接，也不算送达。回调同步执行、要快；它 panic 时这一帧按丢弃处理并计 `kxed_topic_outbound_filter_panic_total`，其他连接不受影响。

`push` 要 `.await`，返回 `Result<bool, PushError>`：`Ok(true)` 是帧已交给对方连接所在进程，`Ok(false)` 是这个 uid 此刻没有在线连接。用户离线是最常见的结局，它不是错误，所以写库之后通知用户直接 `?` 即可，对方离线时请求照常成功：

<!-- 不编译：只示意调用，ChatPosted 由应用定义 -->
```rust,ignore
ctx.push("alice", ChatPosted { .. }).await?;
```

要把离线报给调用方的接口自己看返回值，例如 `if !ctx.push(uid, event).await? { return Err(kxed::error::Reject::NoRoute.into()); }` 返回 404。多进程时已知 uid 所在进程就只把帧交给发往它的有界发送队列，不等确认，`Ok(true)` 不代表客户端已经收到；只有本进程还没有该 uid 路由的收敛期才向候选进程扇出，并最多等 1 秒确认，这期间对同一个离线 uid 1 秒内推送超过 4 次时，没有否定确认的那几次返回 `Rejected(Busy)`（503）。

要确认送达的通知由客户端回执或改用持久的 Task、durable 订阅。`PushError::Unconfirmed` 是收敛期等确认超时或断连，帧可能已经送达，调用方不能原样重发，否则用户可能收到两次；`Rejected` 表示确定没有送达（满载、超限或投递面已关闭）。写库之后的 `push` 遇到 `Busy` 时，`?` 会让客户端按 503 重发已完成的写入，这种位置写 `.await.after_side_effect()?`，见 [返回错误](02-http.md#返回错误)。

`PushError::InvalidGuard`（500 `push_invalid_guard`）表示 uid 带 `:` 而 `:` 之前不是合规则的小写 guard 名，多半是 `Uid::of("Admin", id)` 这类写错的 guard 名，没有发出任何帧；`disconnect_user` 对同样的 uid 返回同一个错误。`bind` 不检查这个形状，自己定的 uid 不写成 `Shop:42`、`system:1`，写 `shop:42` 或不带 `:`。

自动化测试里用 `TestApp` 的 `assert_broadcast::<E>(topic, |event| ..)`、`assert_pushed::<E>(uid, |event| ..)`、对应的 `_times` 次数断言与 `assert_nothing_broadcast()`、`assert_nothing_pushed()` 断言发出了哪些 `push` 与 `broadcast`，`broadcasts::<E>(topic)` 与 `pushes::<E>(uid)` 取出记录，不必先建 WebSocket；要断言客户端收到的帧时用 `app.ws(path)`，见 [testing README 的 broadcast 与 push 断言](../../crates/kxed/src/testing/README.md#eventbroadcast-与-push-断言)。

## 服务端订阅 topic

服务端代码收 topic 广播用 `ctx.subscribe_topic("rooms.7")?`，例如把房间消息写进搜索索引的后台循环。返回的 `TopicSubscription` 是 `Stream<Item = TopicMessage>`，用 `StreamExt::next` 逐条读，`message.is(name)` 判断 Event 名，`message.decode::<E>()?` 取值。

它不经频道规则，本进程与其他进程 `broadcast` 到这个 topic 的 Event 都送达；进程内缓冲 64 条，读得慢时丢新消息并计 `kxed_topic_subscription_drop_total`，广播方不受影响；丢弃即退订，runtime 停止后流结束。

每个订阅在本进程连接表里占一项，计入 `kxed_connection_registry_entries`，不占 `server.connections.max`。broadcast 尽力投递，要可靠处理的事由发布方另外 `ctx.emit(event)`，用 `#[on(E, durable)]` 订阅。

## 频道与浏览器客户端

浏览器自己申请订阅 topic，服务端按 `App::channel` 的规则判定是否放行。放行后，`broadcast` 到这个 topic 的 Event 照常送达：

<!-- 不编译：只示意装配，Order 与 db 由应用定义 -->
```rust,ignore
App::new()
    .channel("news", |_, _| async { Ok(true) })
    .channel("orders.{id}", |ctx: ChannelCtx, params: ChannelParams| async move {
        let id: i64 = params.get("id")?;
        Ok(Order::owner(ctx.db()?.as_ref(), id).await? == ctx.require_identity().await?.subject())
    })
    .ws("/ws", kxed::net::channels())
    .routes(|router| {
        router.route("/kxed/channels.js", get(kxed::net::channels_script));
    })
```

- topic 以 `.` 分段。`{name}` 匹配一段，`{*rest}` 匹配其后全部。含 `/` 的 topic 不匹配任何规则。
- 没有规则匹配的 topic 一律拒绝。公开 topic 也要登记一条返回 `Ok(true)` 的规则。
- 规则返回 `false` 或 4xx 错误时拒绝（403 `channel_denied`），身份失效时 401，5xx 错误时 503 `channel_unavailable`，都不放行。
- `Ws::subscribe(topic)` 与 `Sse::from_topic(&ctx, topic)` 走同一张规则表；Livecell 页面没有自己的 `TopicAuthorizer` 时也按它判定，见 [LIVECELL 的 topic 授权](../LIVECELL.md#topic-授权)。
- 规则回调里复查身份，凭据撤销后再订阅返回 401。
- 每条连接至多加入 256 个 topic，超出时返回 429 `topic_limit_exceeded`。

`kxed::net::channels()` 的帧都是 JSON。控制帧带 `type` 字段；经 topic 广播来的 Event 是 `{"kind":"<名字>","body":{..},"topic":"<topic>"}` 信封，客户端按 `kind` 分发，监听函数的第二个参数带 `topic`：

| 方向 | 帧 |
| --- | --- |
| 客户端 -> 服务端 | `{"type":"subscribe","topic":"orders.42"}`，重连后加 `"resume":true` |
| 客户端 -> 服务端 | `{"type":"unsubscribe","topic":"orders.42"}` |
| 客户端 -> 服务端 | `{"type":"whisper","topic":"chat.1","event":"typing","data":{..}}`，同 topic 的其他连接收到 `{"kind":"kxed.whisper","body":{"event":"typing","data":{..}},"topic":"chat.1"}` |
| 服务端 -> 客户端 | `{"type":"subscribed","topic":"orders.42"}` |
| 服务端 -> 客户端 | `{"type":"resumed","topic":"orders.42","lagged":true}` |
| 服务端 -> 客户端 | `{"type":"denied","topic":"orders.7","status":403,"error":"channel_denied"}` |
| 服务端 -> 客户端 | `{"type":"unsubscribed","topic":"orders.42"}` |
| 服务端 -> 客户端 | `{"type":"error","error":"bad_frame"}`，连接保持打开 |
| 服务端 -> 客户端 | `{"type":"unauthorized"}`：身份已登出、被撤销或过期，服务端随后关闭连接，`KxedChannels` 不重连并以 `onClosed(4001, "unauthorized")` 通知 |

topic 广播没有回放缓冲，断线期间的事件已经丢失，所以 `resumed` 的 `lagged` 恒为 `true`，客户端收到后重新拉取数据。

浏览器客户端由 `kxed::net::channels_script` 提供，是独立脚本，不属于 Livecell 的 `runtime.js`：

```html
<script src="/kxed/channels.js"></script>
<script>
  const channels = new KxedChannels(`wss://${location.host}/ws`, {
    onResumed: (topic) => reloadOrders(topic),
    onDenied: (topic, status, error) => console.warn(topic, status, error),
    onClosed: (code) => code === 4001 && location.assign("/login"),
  });
  channels.subscribe("orders.42").subscribe("orders.43");
  channels.on("OrderShipped", (body, { topic }) => render(topic, body));
</script>
```

- 断线后按 full jitter 重连：等待时间在 0 到 `min(30s, 0.5s × 2^n)` 之间均匀取值。重连后带 `resume: true` 重新订阅，每次都重新授权。
- close code 4001（凭据失效）与 1008（策略断开）不重连，交给 `onClosed`。
- 订阅返回 503 时按同一退避重试这个订阅，每个 topic 各自计次，订阅成功后归零；其余拒绝交给 `onDenied`。

「正在输入」这类不必经过业务逻辑的客户端事件（Laravel Echo 的 whisper）缺省关闭，服务端写 `.allow_whisper("chat.{id}")` 按 topic 模式打开。浏览器用 `channels.whisper("chat.1", "typing", { name })` 发出，服务端转给同 topic 的其他连接，不回给自己；对方用 `channels.onWhisper("typing", (data, { topic }) => ..)` 接收。

未订阅、没有打开、`data` 超过 4 KiB 或超出速率（每条连接每秒 10 帧、每个 topic 每秒 50 帧）时 `onDenied` 收到拒绝，第四个参数是事件名，不影响订阅，原因码见 [SPEC 的频道规则](../SPEC.md#频道规则)。要校验或落库的输入仍走自己的 handler。

带登录身份的 channels 连接由框架按 primary guard 身份的 `identity.uid()` 登记，不用自己 `bind`。uid 的文本是 `<guard>:<subject>`，两个 guard 的同名 subject 是两个人：`ctx.push(identity.uid(), ..)` 或 `ctx.push(Uid::of(&guard, id), ..)` 能送达它，撤销该用户在这个 guard 上的全部凭据或 `disconnect_user` 会立即关闭它，`onClosed` 收到 4001。

`Sse::from_topic` 的流同样登记，被撤销时最后一帧是 `kxed.unauthorized`。多个 guard 都开了频道时，频道规则除了 subject 还要比较 `identity.guard()`，否则另一个 guard 的同名用户也能订阅。

浏览器建立 WebSocket 时会自动带上 cookie，按 cookie 认证的频道要防跨站连接：注册 `SecurityPlugin` 并保持 `security.cors.enforce_websocket_origin` 的缺省值，跨站页面发起的升级请求会被拒绝。不注册 `SecurityPlugin` 时，在频道规则之外自己检查 `Origin`，或改用 `Authorization` 头认证。

## presence channel

第一段是 `presence` 的 topic 是 presence channel，对应 Laravel 的 presence channel：带登录身份的连接订阅成功后按 `identity.uid()` 登记为成员，订阅者能拿到在线成员表，并在成员加入与离开时收到通知。成员的 `info` 由 `App::presence_info` 给出，没有登记时是 `null`：

<!-- 不编译：只示意装配，User 与 db 由应用定义 -->
```rust,ignore
App::new()
    .channel("presence.room.{id}", |ctx: ChannelCtx, _| async move {
        Ok(ctx.require_identity().await.is_ok())
    })
    .presence_info(|ctx: ChannelCtx| async move {
        let user = User::find(ctx.db()?.as_ref(), ctx.require_identity().await?.subject()).await?;
        Ok(serde_json::json!({ "name": user.name }))
    })
    .ws("/ws", kxed::net::channels())
```

```html
<script>
  const room = channels
    .join("presence.room.42")
    .here((members) => renderMembers(members))
    .joining((member) => addMember(member.id, member.info.name))
    .leaving((member) => removeMember(member.id));
</script>
```

| 帧 | 时机 |
| --- | --- |
| `{"type":"presence_state","topic":"presence.room.42","members":[{"id":"user:alice","info":{"name":"Alice"}}],"truncated":false}` | 每次订阅成功后发给这条连接，`here` 收到 `members` |
| `{"type":"presence_diff","topic":"presence.room.42","joins":[{"id":"user:bob","info":{"name":"Bob"}}],"leaves":[]}` | `id` 是成员的 uid；uid 在全集群的第一条连接加入时进 `joins`，最后一条连接离开、或它所在的进程崩溃后被移出集群时进 `leaves`；客户端先处理 `leaves` 再处理 `joins`，每个成员各调用一次 `leaving` 或 `joining` |

- 一次进程离开、连接关闭或对端同步的全部变化，在每个 topic 合成一帧 `presence_diff`，大房间里一个进程崩溃不会给每个订阅者发几千帧。
- 发送队列满、收不下 diff 的连接，以及超过 256KiB 的大 diff，改发一帧 `presence_state` 纠正成员表，连接不断开，`here` 会再收到一次全量，不会留下已离开的成员。自己写的 `Ws` handler 用 `join` 或 `join_with` 加入 `presence.` 开头的 topic 时，订阅期间同样可能收到 `presence_state`，收到时整体替换成员表。

- 同一用户开多个标签页或连到不同进程，只产生一次加入，全部关闭后产生一次离开。
- 匿名连接可以订阅并看到成员表，不会被登记为成员。
- `info` 序列化后至多 512 字节，每个进程至多登记 16384 条。
- handler 里读成员表用 `ctx.topic_presence(topic, limit)?`，它读本进程持有的全集群副本，不发网络请求；只需要加入了 topic 的 uid 时用 `topic_members`。
- 自己写的 `Ws` handler 用 `socket.join_with(&topic, &json!({ "name": name }))?` 登记成员，要先 `bind`。

handler 里有两种读成员的写法：

| 写法 | 覆盖哪些成员 | 一致性与失败 |
| --- | --- | --- |
| `ctx.topic_presence(topic, limit)?` | 经 presence channel 或 `join_with` 登记的成员，带 `info` | 同步读本进程的副本，不发网络请求；远端变化最终一致，进程崩溃后它名下的成员要等集群判定离开才消失 |
| `ctx.topic_members(topic, limit).await?` | 全部 `join` 了这个 topic 且绑定了 uid 的连接，只有 uid | 当场询问各进程；2 秒内没应答的进程记进 `unreachable`，并发查询过多时返回 503 `presence_topic_members_busy`，可重试 |

多进程下成员变化通常毫秒级可见；进程崩溃后它名下的成员在集群判定它离开之后（默认数秒）才产生离开，语义见 [kxed-presence 的成员跟踪](../../capabilities/presence/README.md#成员跟踪)。

## 断开用户

`ctx.disconnect_user(uid, CloseReason::Unauthorized)?` 关闭全集群绑定到 `uid` 的连接，客户端收到 close code 4001；封禁、踢下线写 `CloseReason::PolicyViolation`，close code 为 1008。返回 `Result<usize, PushError>`，值是本进程关闭的条数。有存活进程没收到通知时返回 `Rejected(Busy)`，本进程的连接已经关闭，重试是幂等的。运维命令进程里返回 `Rejected(Closed)`，guard 名写错时返回 `InvalidGuard`。

认证 plugin 在任一 guard 上执行 `revoke(subject, RevokeScope::All)` 后，自动断开 uid 等于 `Uid::of(该 guard, subject)` 的连接（close code 4001），另一个 guard 的同名 subject 不受影响，所以自己 `bind` 的连接写 `bind(identity.uid())`。按会话、设备或「除当前外」撤销分不出是哪条连接，由身份复查生效：`channels()` 连接每秒复查一次，失效时退出全部 topic 并发 `unauthorized` 帧后关闭，见 [认证合同](../AUTH.md#撤销与活动)。

## 业务 TCP 与 UDP

业务 TCP 与业务 UDP 用具名监听注册：`App::tcp("game", TcpService::new(handler))` 的 handler 收到一条连接的 `Tcp`，`App::udp("game", UdpService::new(handler))` 的 handler 收到一个数据报的 `Udp`，这些类型在 `kxed::net`。两者与 `Ws` 一样直接读 state 与 config；业务 TCP 没有认证层，身份由业务协议自己建立。

`Udp` 的 `reply` 与 `reply_bytes` 只回复本数据报的来源，`bind(uid)` 只绑定本来源。UDP 来源地址可以伪造，所以来源尚未 `bind` 时，对它的回复累计不超过入站数据报字节数的 3 倍，超出返回 `Reject::TooLarge` 并计入 `kxed_udp_reply_reject_total{reason="amplification"}`。

业务协议先认证再 `bind`，之后不受这个预算约束。分帧、监听配置与 UDP 合同见 [SPEC 第 6 节](../SPEC.md#6-业务-tcp-和业务-udp)。

## Event 的信封与名字

Event 发到 WebSocket 客户端时是一层固定信封：`{"kind":"<名字>","body":{<字段>}}`。`kind` 就是 Event 的 `name`：没写时取类型名，本例是 `ChatPosted`；写 `#[event(name = "chat.posted")]` 时取写的值。经 `broadcast` 送达的信封在末尾多一个 `"topic":"<topic>"`，`send` 与 `push` 的没有。

同一个 `name` 也是 Event 跨进程投递的声明名。给已上线的 Event 改类型名时写 `name` 固定旧值，规则见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

给 Event 加字段时写 `#[serde(default)]`，新旧进程在滚动升级期间互通，兼容规则见 [SPEC 的载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)。

本篇只把 Event 直接广播给连接。用 `emit` 发布 Event、用 `#[on]` 订阅它的写法见 [Event 订阅](07-events.md)。

## 连接存活

框架提供的首帧与读空闲期限：

| 协议 | 条件 | 行为 | 配置与指标 |
|---|---|---|---|
| WebSocket | 连续 `server.websocket.read_idle_timeout`（默认 60 秒）没有任何入站帧，Pong 也算入站帧 | 关闭连接，`recv` 结束 | 服务端每 `min(15s, read_idle_timeout / 4)` 发一次 Ping，有出站流量时也照发；计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| 业务 TCP | handler 在 `Tcp::recv` 等第一帧超过 `server.tcp.first_frame_timeout`（默认 10 秒） | 关闭连接，`recv` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| 业务 TCP | handler 在 `Tcp::recv` 等后续数据超过 `server.tcp.read_idle_timeout`（默认 5 分钟） | 关闭连接，`recv` 返回 `None` | `reason="read_idle"`；只在 handler 等待 `recv` 时计时 |

除读空闲期限外，连接存活上限如下，handler 是否在 `recv` 都成立：

- 业务 TCP 对端静默消失且没有待确认出站数据：所有平台由 TCP keepalive 在约 60 秒内断开。
- WebSocket 对端静默消失：收不到 Pong，读空闲期限到期即断开，默认 60 秒，与平台无关。读泵只在 socket 上等待时计时，handler 收到数据帧后不再 `recv` 时读泵停在那一帧上，这时由下面的出站检查发现对端离开。
- handler 只推送、不再 `recv` 时，对端离开由出站 writer 发现：WebSocket 的定时 Ping 在对端已关闭或 close 握手已完成时写失败，约 30 秒内断开；业务 TCP 的 writer 空闲满 15 秒就读取 socket 上待取的错误（RST 或 keepalive 超时），在错误出现后 15 秒内断开。
- `Tcp::recv` 读到 FIN 即结束连接，此后产生的回复被丢弃。协议需要「客户端发完请求再等回复」时，客户端不能先 `shutdown(Write)`。
- 半关闭只对从不 `recv` 的只推送 handler 存在：客户端正常关闭（FIN）后，连接仍占着连接槽。handler 继续推送时，客户端的 RST 让下一次写或空闲检查结束连接；一直不推送时，Linux 客户端约 75 到 90 秒后断开（`tcp_fin_timeout` 默认 60 秒，加 keepalive 探测与最多 15 秒空闲检查）。
- 客户端只 `shutdown(Write)` 而仍在读取时属于正常半关闭，连接一直保留。
- 框架写 socket 时 60 秒内写不进去（对端消失或不再读取）：所有平台都关闭连接，仍在线但长期不读的客户端同样会被断开。
- 数据已写进内核发送缓冲区但对端不再确认：Linux 与 Android 由 `TCP_USER_TIMEOUT` 在 60 秒内断开；其他平台（包括 macOS）要等下一次写触发上一条，或等内核重传超时放弃，通常是数分钟级。

## 参考

- [Event 订阅](07-events.md)：`emit`、`#[on]` 与 durable 订阅
- [SPEC 第 6 节](../SPEC.md#6-业务-tcp-和业务-udp)：业务 TCP、UDP 的分帧与监听合同
- [`PLUGIN.md` 第 6 节](../PLUGIN.md#6-注册-websocket-handler)：plugin 注册 WebSocket
