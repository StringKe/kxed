# WebSocket

This page writes a chat WebSocket: the first frame joins a room, and every later message is broadcast to every connection in that room.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-websocket"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/ws.rs`:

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

/// The first frame is a join; every later frame is one message.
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

`src/main.rs`:

```rust
mod ws;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

`App::ws(path, handler)` registers a WebSocket route on the HTTP listener, and the handler is an `async fn(Ws) -> Result<(), AppErr>`. `Ws` is the read and write handle of this connection; to write to it from another task, clone `sink()` and take it along. The connection stays on the accepting process and is never forwarded between processes.

`#[event]` adds the serde derives itself, and `ChatPosted` needs no registration on `App`: declarations are recorded through inventory and validated together at startup, and two Events with the same name make startup fail. `bind` accepts `&str`, `String` or `kxed::net::Uid`.

For the demo this page lets the client report its own `user` in the first frame, so any client can claim someone else's uid and receive the `push` meant for them. A real application takes the uid only from the authenticated identity: `socket.bind(socket.require_identity().await?.uid())?`, a uid that carries the guard so revoking the credentials can close the connection; see the [authentication guide](13-auth.md) for signing in and the [security boundary of the full-backend example](../../../examples/full-backend/README.md#安全边界) for the complete approach.

## Verification

The part that needs no extra tool: a non-upgrade GET on the same path returns `426 Upgrade Required`.

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/ws
```

Expected output:

```text output
426
```

The full round trip needs a WebSocket client such as `websocat`:

```bash exec
websocat ws://127.0.0.1:8080/ws
```

Once connected, type the two lines below one at a time, pressing Enter after each to send one frame:

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

Two lines are expected back:

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello"},"topic":"room:lobby"}
```

## Ws methods

Without `server.websocket.bind`, WebSocket upgrades on the HTTP port; once it is configured, all registered WebSocket routes move to that dedicated listener and the HTTP port no longer accepts upgrades.

| `Ws` method | Notes |
|---|---|
| `recv().await -> Result<Option<WsFrame>, AppErr>` | Reads the next frame; `None` means the peer has left, a bad frame returns a 400 `Err` and an oversized message closes the connection with 1009; details follow the table |
| `WsFrame::json::<T>() -> Result<T, AppErr>` | Text and binary frames are both decoded as JSON; failure is 400 |
| `send_text(impl Into<Utf8Bytes>) -> Result<(), Reject>` | Non-blocking attempt; a full queue returns `Reject::Busy`; `String`, `&str` and Axum's `Utf8Bytes` can be passed directly without another UTF-8 check |
| `send_bytes(Bytes) -> Result<(), Reject>` | Same as above for binary frames |
| `send_text_wait(..).await -> Result<(), Reject>` | The only waiting send; waits up to 1 second and is cut short when the connection ends |
| `bind(uid)` / `unbind()` | Registers the connection in Presence so that `push(uid, event)` can find it; `uid` can be `&str`, `String` or `Uid`; for a signed-in user write `identity.uid()` |
| `join(&str)` / `leave(&str)` | In-process topic membership, the delivery surface of `broadcast(topic, event)`; `join` adds the connection directly on the server side without checking channel rules |
| `join_with(&str, &meta)` | Joins a topic and tracks the connection as a member under its bound uid with JSON metadata; presence subscribers of the topic receive joins and leaves, see [presence channel](#presence-channel) below |
| `subscribe(&str).await?` | Joins the topic after checking the `App::channel` rules, see [Channels and the browser client](#channels-and-the-browser-client) below |
| `filter_outbound(\|topic, frame\| ..)?` | Rewrites or drops topic broadcasts per receiver before they are written to this connection, see [Push and broadcast](#push-and-broadcast) |
| `connection_id()` | The connection's identifier within this process, passed to `broadcast(..).except(..)` |
| `client_ip() -> Option<IpAddr>` | The `ClientIp` of the handshake request, the same answer an HTTP handler gets, see [Client IP](15-tls-grpc.md#client-ip) |
| `close()` | Requests that the connection close |
| `send(event)` | Sends one typed Event to this connection only |
| `sink() -> &Arc<dyn ConnectionSink>` | The underlying write surface, which can be cloned and held across tasks |
| `identity()` / `identity_of(guard)` | Identity authenticated for the primary guard or the named guard on the HTTP upgrade request; `None` without an authentication plugin. This is a snapshot taken at the upgrade and is not checked again on the connection; use `require_identity` on the next row to tell whether the user is still signed in |
| `require_identity().await?` / `require_identity_of(guard).await?` | For connections that require a signed-in user: no identity, or a sign-out, revocation or expiry after the upgrade, returns 401 `unauthorized`; a temporarily unavailable authentication store returns 503 `authentication_unavailable`. By default every call checks the identity again and records activity; the cost of each check is in [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动) |
| `require_role(role).await?` / `require_permission(permission).await?` | Admit by role or permission: a missing one returns 403 `forbidden`; no identity, or a sign-out or revocation after the upgrade, returns 401; it checks again at the same pace as `require_identity`, see [Roles and permissions](13-auth.md#roles-and-permissions) |
| `revalidate_every(interval)` | Sets the interval at which this connection checks the identity again; a sign-out, revocation or change of grants takes effect at the next interval at the latest. How checks behave within the interval and how to choose its value are in [revocation and activity in the auth contract](../../AUTH.md#撤销与活动); without this call every check revalidates |
| `is_identity_unavailable()` / `is_identity_unavailable_of(guard)` | The authentication store of that guard was unavailable at upgrade, so a missing identity does not mean signed out |

Like every other context, `Ws` calls `state`, `require_state`, `config` and `app()` directly, as well as `submit`, `emit`, `resident`, `push` and `broadcast`; every entry point is in [SPEC's cross-capability calls at a glance](../../SPEC.md#121-跨能力调用一览).

On a connection with dense messages, such as chat or real-time collaboration, set the interval once before the loop and keep checking on every message inside it:

<!-- not compiled: shows the shape only; handle is defined by the application -->
```rust,ignore
socket.revalidate_every(std::time::Duration::from_secs(1));
while let Some(frame) = socket.recv().await? {
    socket.require_role("member").await?;
    handle(&socket, frame).await?;
}
```

One second is the pace at which SSE and Livecell server pushes check again.

How `recv` ends and fails:

- `None` means the peer has left: a close frame, a disconnect without a close frame, RST, a liveness timeout (`TimedOut`) or an unreachable route. The handler is then cancelled at its next suspension point and can only do synchronous cleanup.
- At process shutdown the handler is stopped directly, without a guarantee of seeing `None` first.
- A client that loses power or network without sending FIN is disconnected by the liveness limits listed below, after which `recv` ends.
- Ping and Pong are answered and swallowed in the background even while the handler is not in `recv`, provided there is no unread prefetched data frame: a handler that stops calling `recv` after receiving a data frame does not answer later Pings.
- A message over 64 KiB (a fragmented one counts its reassembled length) never reaches the handler: the connection closes with close code 1009 (reason `message_too_big`) and `recv` does not return that message; other connections in the process are unaffected.
- Protocol violations and invalid UTF-8 return a 400 `Err`. When the handler passes it out with `?`, the framework logs it only at DEBUG, while 5xx is logged at ERROR; the level table is in [SPEC section 14](../../SPEC.md#14-可观测性).

Returning `Err` from the handler closes the connection: the framework sends a close frame without a close code or reason, the error goes only to the log, and the client sees the same as a normal close. When one bad message should not drop the connection, `match` the parse result yourself and report it instead of passing it out with `?`:

<!-- not compiled: shows the error handling only; ChatIn and handle are defined by the application -->
```rust,ignore
while let Some(frame) = ws.recv().await? {
    match frame.json::<ChatIn>() {
        Ok(message) => handle(&ws, message).await?,
        Err(error) => ws.send_text(kxed::serde_json::json!({ "error": error.code() }).to_string())?,
    }
}
```

The framework already enforces first-frame and read-idle deadlines, so handlers need no timeout around `recv`; the deadlines and when a connection is dropped are in [Connection liveness](#connection-liveness) on this page.

`ConnectionSink` is owned by `kxed-core`, and `Ws::sink()` is its only source. A plugin that depends only on `kxed-core` registers WebSocket routes through `WsRoutes::ws(path, handler)` with the same `Fn(Ws)` signature; the differences are in [`PLUGIN.md` section 6](../../PLUGIN.md#6-注册-websocket-handler).

## Push and broadcast

`push(uid, event)` and `broadcast(topic, event)` locate target connections across processes, while `send*` writes only to the current connection. A broadcast is delivered to every connection on the topic, including the one that sent the message. When the sender has already updated its own UI, write `.except(socket.connection_id())` to skip the sender's connection:

<!-- not compiled: shows the call only; topic and ChatPosted are defined by the application -->
```rust,ignore
socket.broadcast(&topic, ChatPosted { .. }).except(socket.connection_id()).await?;
```

`connection_id()` is valid only within this process and is never sent to clients; the exclusion applies only to the fan-out on the process that starts the broadcast, which is always where the sender's connection lives.

`broadcast` is written `.await?` like `push` and `emit`; it delivers when awaited, does not wait for acknowledgement from remote processes, and returns `Result<(), BroadcastError>` with the same rule as `emit`: it returns `Ok` when any connection on this process or any remote process accepted the frame, and also `Ok` when there is no target at all, meaning no connection on this process and no live remote process. With N>1, `broadcast` does not check whether a peer has members and sends one frame to every live remote process, so even when the room is empty it returns `Rejected(reject)` if every peer rejected the frame (session queue full, frame over the limit, peer disconnected), with the class, code and status of the inner `Reject`. An HTTP handler can use `?` directly.

`Rejected` does not mean the room is empty; to find out whether anyone is online use `topic_members` or `is_online`. When some members were rejected (for example a connection's send queue was full) it still returns `Ok`; the rejected part is counted in `kxed_topic_partial_busy_total`, logged as a rate-limited warn and reported by the alert `KxedTopicPartialDeliveryFailing`.

broadcast is best effort; do not wrap it in `CallRetry` or let the client resend the whole request, or connections that already received it receive it again.

When the same broadcast must differ per receiver (Phoenix's `intercept`), write `socket.filter_outbound(|topic, frame| ..)?` in the handler: `frame` is the JSON envelope with `topic`; returning `Some(WsFrame::Text(..))` writes the rewritten content, and returning `None` skips this connection and does not count as delivered. The callback runs synchronously and must be quick; when it panics the frame is dropped and counted in `kxed_topic_outbound_filter_panic_total`, and other connections are not affected.

`push` must be awaited and returns `Result<bool, PushError>`: `Ok(true)` means the frame was handed to the process holding the user's connection, and `Ok(false)` means the uid has no online connection right now. An offline user is the most common outcome and not an error, so notifying a user after a database write just uses `?`, and the request still succeeds when the user is offline:

<!-- not compiled: shows the call only; ChatPosted is defined by the application -->
```rust,ignore
ctx.push("alice", ChatPosted { .. }).await?;
```

An endpoint that must report the user as offline checks the value itself, for example `if !ctx.push(uid, event).await? { return Err(kxed::error::Reject::NoRoute.into()); }` returns 404. With multiple processes, once the process holding the uid is known, `push` only hands the frame to the bounded send queue toward it and does not wait for confirmation, so `Ok(true)` does not mean the client has received it; only during convergence, while this process has no route for the uid yet, does it fan out to the candidate processes and wait at most 1 second for confirmation, and pushing more than 4 times within 1 second to the same offline uid then returns `Rejected(Busy)` (503) for the pushes without a negative confirmation.

Notifications that must be confirmed need a client receipt, or a durable Task or durable subscriber instead. `PushError::Unconfirmed` is a confirmation timeout or disconnect during convergence; the frame may already have been delivered, so the caller must not resend it as is or the user may receive it twice. `Rejected` means it was certainly not delivered (full, too large or the delivery side is closed). When a `push` after a database write gets `Busy`, `?` would make the client resend the completed write on the 503; write `.await.after_side_effect()?` there, see [Returning errors](02-http.md#returning-errors).

`PushError::InvalidGuard` (500 `push_invalid_guard`) means the uid contains `:` and the text before it is not a valid lowercase guard name, most often a misspelled guard such as `Uid::of("Admin", id)`; no frame was sent, and `disconnect_user` returns the same error for such a uid. `bind` does not check this shape, so a uid you choose yourself is never written like `Shop:42` or `system:1`; write `shop:42` or leave out the `:`.

In automated tests, `TestApp`'s `assert_broadcast::<E>(topic, |event| ..)` and `assert_pushed::<E>(uid, |event| ..)`, their `_times` counterparts and `assert_nothing_broadcast()`, `assert_nothing_pushed()` assert which `push` and `broadcast` calls were made, with no WebSocket needed, and `broadcasts::<E>(topic)`, `pushes::<E>(uid)` return the records; to assert the frames a client receives, use `app.ws(path)`, see [broadcast and push assertions in the testing README](../../../crates/kxed/src/testing/README.md#eventbroadcast-与-push-断言).

## Subscribing to a topic on the server

Server code receives topic broadcasts with `ctx.subscribe_topic("rooms.7")?`, for example a background loop that writes the messages of a room into a search index. The returned `TopicSubscription` is a `Stream<Item = TopicMessage>`: read it with `StreamExt::next`, check the Event name with `message.is(name)` and get the value with `message.decode::<E>()?`.

It does not go through the channel rules, and Events `broadcast` to the topic on this process and on other processes are all delivered; it buffers 64 messages in the process, and when it is read too slowly new messages are dropped and counted in `kxed_topic_subscription_drop_total` without affecting the broadcaster; dropping it unsubscribes, and the stream ends after the runtime stops.

Each subscription takes one entry in this process's connection registry and counts in `kxed_connection_registry_entries`, but does not take a `server.connections.max` slot. broadcast is best effort, so work that must be handled reliably is also published by the sender with `ctx.emit(event)` and subscribed with `#[on(E, durable)]`.

## Channels and the browser client

The browser asks to subscribe to a topic itself, and the server decides with the `App::channel` rules whether to let it in. Once admitted, Events `broadcast` to the topic are delivered as usual:

<!-- not compiled: shows the wiring only; Order and db are defined by the application -->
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

- Topics are split into segments by `.`. `{name}` matches one segment and `{*rest}` matches everything after it. A topic containing `/` matches no rule.
- A topic that matches no rule is always denied. Public topics also need a rule that returns `Ok(true)`.
- A rule that returns `false` or a 4xx error denies the subscription (403 `channel_denied`), an invalid identity gives 401 and a 5xx error gives 503 `channel_unavailable`; none of them admit the connection.
- `Ws::subscribe(topic)` and `Sse::from_topic(&ctx, topic)` use the same rule table; Livecell pages without their own `TopicAuthorizer` are decided by it too, see [topic authorization in LIVECELL](../../LIVECELL.md#topic-授权).
- Rules recheck the identity, so subscribing again after the credential was revoked returns 401.
- Each connection joins at most 256 topics; beyond that the subscription returns 429 `topic_limit_exceeded`.

All frames of `kxed::net::channels()` are JSON. Control frames carry a `type` field; Events broadcast to a topic arrive in the `{"kind":"<name>","body":{..},"topic":"<topic>"}` envelope; the client dispatches them by `kind`, and the second argument of a listener carries the `topic`:

| Direction | Frame |
| --- | --- |
| client -> server | `{"type":"subscribe","topic":"orders.42"}`, with `"resume":true` after a reconnect |
| client -> server | `{"type":"unsubscribe","topic":"orders.42"}` |
| client -> server | `{"type":"whisper","topic":"chat.1","event":"typing","data":{..}}`; the other connections on the topic receive `{"kind":"kxed.whisper","body":{"event":"typing","data":{..}},"topic":"chat.1"}` |
| server -> client | `{"type":"subscribed","topic":"orders.42"}` |
| server -> client | `{"type":"resumed","topic":"orders.42","lagged":true}` |
| server -> client | `{"type":"denied","topic":"orders.7","status":403,"error":"channel_denied"}` |
| server -> client | `{"type":"unsubscribed","topic":"orders.42"}` |
| server -> client | `{"type":"error","error":"bad_frame"}`, the connection stays open |
| server -> client | `{"type":"unauthorized"}`: the identity was signed out, revoked or expired; the server then closes the connection, and `KxedChannels` does not reconnect and calls `onClosed(4001, "unauthorized")` |

Topic broadcasts have no replay buffer and events sent while the client was disconnected are lost, so `lagged` in `resumed` is always `true`; the client reloads its data when it receives it.

`kxed::net::channels_script` serves the browser client. It is a standalone script, not part of Livecell's `runtime.js`:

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

- After a disconnect it reconnects with full jitter: the wait is uniform between 0 and `min(30s, 0.5s × 2^n)`. After reconnecting it subscribes again with `resume: true`, and every subscription is authorized again.
- Close codes 4001 (credential no longer valid) and 1008 (policy disconnect) do not reconnect and go to `onClosed`.
- A subscription that gets 503 is retried with the same backoff, counted per topic and reset once the subscription succeeds; other denials go to `onDenied`.

Client events that need no business logic, such as "is typing" (Laravel Echo's whisper), are off by default; the server turns them on per topic pattern with `.allow_whisper("chat.{id}")`. The browser sends them with `channels.whisper("chat.1", "typing", { name })`; the server forwards them to the other connections on the topic, not back to the sender, and they receive them with `channels.onWhisper("typing", (data, { topic }) => ..)`.

When the topic is not subscribed or not turned on, `data` exceeds 4 KiB or the rate is exceeded (10 per second per connection, 50 per second per topic), `onDenied` receives the denial with the event name as the fourth argument and the subscription stays; the codes are in [channel rules in SPEC](../../SPEC.md#频道规则). Input that must be validated or stored still goes through your own handler.

A channels connection that carries a login identity is registered by the framework under `identity.uid()` of its primary guard identity, so you do not `bind` it yourself. The uid reads `<guard>:<subject>`, so the same subject under two guards is two people: `ctx.push(identity.uid(), ..)` or `ctx.push(Uid::of(&guard, id), ..)` reaches it, and revoking all of that user's credentials on this guard or calling `disconnect_user` closes it at once, with `onClosed` receiving 4001.

A stream from `Sse::from_topic` is registered the same way and ends with a `kxed.unauthorized` frame when revoked. When several guards serve channels, a channel rule compares `identity.guard()` as well as the subject, otherwise a user with the same subject under another guard can subscribe too.

Browsers attach cookies to a WebSocket handshake automatically, so channels authenticated by cookie need protection against cross-site connections: register `SecurityPlugin` and keep the default of `security.cors.enforce_websocket_origin`, which rejects upgrade requests started by a cross-site page. Without `SecurityPlugin`, check `Origin` yourself in addition to the channel rules, or authenticate with the `Authorization` header.

## presence channel

A topic whose first segment is `presence` is a presence channel, the counterpart of a Laravel presence channel: once a connection with a login identity subscribes, it is tracked as a member under `identity.uid()`, subscribers get the list of online members, and they are notified when members join and leave. `App::presence_info` provides each member's `info`; without it `info` is `null`:

<!-- not compiled: shows the wiring only; User and db are defined by the application -->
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

| Frame | When |
| --- | --- |
| `{"type":"presence_state","topic":"presence.room.42","members":[{"id":"user:alice","info":{"name":"Alice"}}],"truncated":false}` | Sent to this connection after every successful subscription; `here` receives `members` |
| `{"type":"presence_diff","topic":"presence.room.42","joins":[{"id":"user:bob","info":{"name":"Bob"}}],"leaves":[]}` | `id` is the member's uid; a uid enters `joins` when its first connection anywhere in the cluster joins, and `leaves` when its last connection leaves or its process crashed and was removed from the cluster; the client applies `leaves` before `joins` and calls `leaving` or `joining` once per member |

- All changes from one process departure, connection close or peer sync are merged into one `presence_diff` frame per topic, so a crashed process in a large room does not send thousands of frames to every subscriber.
- A connection whose send queue is full and cannot take a diff, and any diff larger than 256KiB, gets one `presence_state` frame instead; the connection stays open, `here` receives the full list again, and no departed member is left behind. Your own `Ws` handler that joins a topic starting with `presence.` through `join` or `join_with` can also receive `presence_state` while subscribed, and should replace the whole member list when it does.

- One user with several tabs, or connected to different processes, produces one join, and one leave after all of them close.
- Anonymous connections can subscribe and see the member list but are not tracked as members.
- `info` is at most 512 bytes once serialized, and each process tracks at most 16384 entries.
- In a handler, read the member list with `ctx.topic_presence(topic, limit)?`; it reads the cluster-wide copy held by this process and sends no network request. Use `topic_members` when you only need the uids that joined a topic.
- In your own `Ws` handler, track a member with `socket.join_with(&topic, &json!({ "name": name }))?` after `bind`.

A handler reads members in one of two ways:

| Call | Which members | Consistency and failures |
| --- | --- | --- |
| `ctx.topic_presence(topic, limit)?` | Members tracked through a presence channel or `join_with`, with their `info` | Reads this process's replica synchronously without a network request; remote changes are eventually consistent, and the members of a crashed process disappear only after the cluster decides it left |
| `ctx.topic_members(topic, limit).await?` | Every connection that joined the topic with a bound uid, uids only | Asks every process on the spot; a process that does not answer within 2 seconds is listed in `unreachable`, and too many concurrent queries return 503 `presence_topic_members_busy`, which can be retried |

With several processes, member changes are usually visible within milliseconds; members of a crashed process leave only after the cluster decides it is gone (a few seconds by default). See [member tracking in kxed-presence](../../../capabilities/presence/README.md#成员跟踪).

## Disconnecting a user

`ctx.disconnect_user(uid, CloseReason::Unauthorized)?` closes every connection bound to `uid` across the cluster, and the client receives close code 4001; for bans and kicks write `CloseReason::PolicyViolation`, close code 1008. It returns `Result<usize, PushError>`, the value being the number of connections closed on this process. When some live process did not receive the notice it returns `Rejected(Busy)`; the connections on this process are already closed and retrying is idempotent. In an operations command process it returns `Rejected(Closed)`, and with a misspelled guard name it returns `InvalidGuard`.

After the auth plugin runs `revoke(subject, RevokeScope::All)` on any guard, it disconnects the connections whose uid equals `Uid::of(that guard, subject)` (close code 4001) and leaves the same subject under another guard alone, so a connection you `bind` yourself uses `bind(identity.uid())`. Revoking by session, by device or "all but the current one" cannot tell which connection is affected and takes effect through identity revalidation: a `channels()` connection revalidates once per second and, when the identity is no longer valid, leaves every topic, sends an `unauthorized` frame and closes, see [the auth contract](../../AUTH.md#撤销与活动).

## Business TCP and UDP

Business TCP and business UDP are registered as named listeners: the handler of `App::tcp("game", TcpService::new(handler))` receives the `Tcp` of one connection, and the handler of `App::udp("game", UdpService::new(handler))` receives the `Udp` of one datagram; these types are in `kxed::net`. Like `Ws`, both read state and config directly; business TCP has no authentication layer, and identity is established by the business protocol itself.

`reply` and `reply_bytes` on `Udp` answer only the source of this datagram, and `bind(uid)` binds only this source. UDP source addresses can be spoofed, so until the source is bound, replies to it are limited to 3 times the inbound datagram bytes in total; beyond that they return `Reject::TooLarge` and count in `kxed_udp_reply_reject_total{reason="amplification"}`.

A business protocol authenticates before calling `bind`, after which this budget no longer applies. Framing, listener configuration and the UDP contract are in [SPEC section 6](../../SPEC.md#6-业务-tcp-和业务-udp).

## Event envelope and names

An Event sent to a WebSocket client arrives in a fixed envelope: `{"kind":"<name>","body":{<fields>}}`. `kind` is the Event's `name`: the type name when none is written, `ChatPosted` here, or the value given in `#[event(name = "chat.posted")]`. An envelope delivered by `broadcast` ends with an extra `"topic":"<topic>"`; those from `send` and `push` do not have it.

The same `name` is also the Event's cross-process name. When renaming the type of an Event that is already in production, write `name` to pin the old value; the rules are in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名).

When adding a field to an Event, write `#[serde(default)]` so old and new processes interoperate during a rolling upgrade; the compatibility rules are in [SPEC's payload encoding and compatibility](../../SPEC.md#710-载荷编码与兼容).

This page only broadcasts the Event straight to connections. Publishing an Event with `emit` and subscribing to it with `#[on]` is in [Event subscriptions](07-events.md).

## Connection liveness

The first-frame and read-idle deadlines the framework enforces:

| Protocol | Condition | Behaviour | Configuration and metrics |
|---|---|---|---|
| WebSocket | No inbound frame for `server.websocket.read_idle_timeout` (default 60 seconds); Pong counts as inbound | Closes the connection; `recv` ends | The server sends a Ping every `min(15s, read_idle_timeout / 4)`, even with outbound traffic; counted in `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| Business TCP | The handler waits in `Tcp::recv` for the first frame longer than `server.tcp.first_frame_timeout` (default 10 seconds) | Closes the connection; `recv` returns `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| Business TCP | The handler waits in `Tcp::recv` for further data longer than `server.tcp.read_idle_timeout` (default 5 minutes) | Closes the connection; `recv` returns `None` | `reason="read_idle"`; timed only while the handler waits in `recv` |

Besides the read-idle deadlines, the connection liveness limits below hold whether or not the handler is in `recv`:

- A business TCP peer that silently disappears with no unacknowledged outbound data is disconnected by TCP keepalive within about 60 seconds on every platform.
- A WebSocket peer that silently disappears sends no Pong, so the read-idle deadline disconnects it, 60 seconds by default on every platform. The read pump only counts time while waiting on the socket; when a handler stops calling `recv` after a data frame, the pump stops on that frame, and the outbound check below detects the departure instead.
- When the handler only pushes and no longer calls `recv`, the outbound writer detects the departure: the periodic WebSocket Ping fails to write once the peer has closed or the close handshake has completed, disconnecting within about 30 seconds; the business TCP writer reads any pending socket error (RST or keepalive timeout) after 15 idle seconds and disconnects within 15 seconds of the error appearing.
- `Tcp::recv` ends the connection on FIN, and replies produced afterwards are dropped. A protocol where the client sends a request and then waits for the reply must not `shutdown(Write)` first.
- Half-close only exists for push-only handlers that never call `recv`: after the client closes normally (FIN), the connection still holds its slot. If the handler keeps pushing, the client's RST lets the next write or idle check end the connection; if it never pushes, Linux clients are disconnected after about 75 to 90 seconds (`tcp_fin_timeout` defaults to 60 seconds, plus the keepalive probe and at most 15 seconds of idle check).
- A client that only calls `shutdown(Write)` and keeps reading is a normal half-close, and the connection stays open.
- When the framework cannot write to the socket within 60 seconds (the peer is gone or no longer reads), every platform closes the connection; a client that is online but never reads is disconnected as well.
- When data is already in the kernel send buffer but the peer stops acknowledging, Linux and Android disconnect within 60 seconds through `TCP_USER_TIMEOUT`; other platforms (including macOS) wait for the next write to trigger the previous item or for the kernel retransmission timeout, usually several minutes.

## Reference

- [Event subscriptions](07-events.md): `emit`, `#[on]` and durable subscriptions
- [SPEC section 6](../../SPEC.md#6-业务-tcp-和业务-udp): framing and listener contract of business TCP and UDP
- [`PLUGIN.md` section 6](../../PLUGIN.md#6-注册-websocket-handler): registering WebSocket routes from a plugin
