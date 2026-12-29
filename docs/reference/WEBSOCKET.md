# WebSocket

[参考手册](README.md)

| 要做什么 | 接口 |
| --- | --- |
| 读写业务数据、订阅事件 | [Procedure 的 `/_rpc/ws`](#订阅中断后如何恢复) |
| 处理自定义文本或二进制帧 | [App::ws](#原始-ws) |
| 转发光标位置或输入状态 | [Socket::relay](#relay-通道) |
| 按用户或主题发消息 | [推送与广播](#推送与广播) · [在线成员](#presence-成员表) |
| 检查压缩、心跳和断线 | [升级与压缩](#升级与压缩) · [连接存活](#连接存活) · [断开用户](#断开用户) |

## 升级与压缩

未设 `server.websocket.bind` 时，WebSocket 复用主 HTTP 端口。设置后，客户端改连对应的独立端口。框架仍会检查升级请求、连接总量和来源配额。连接失败时先核对 URL、代理转发的升级头和[连接槽](LIMITS.md#12-http长连接与网络传输)。

HTTP 升级请求携带兼容的 `permessage-deflate` 时，响应头 `Sec-WebSocket-Extensions` 会带上 `server_no_context_takeover` 和 `client_no_context_takeover`。两端逐条消息重置压缩上下文。客户端未请求压缩、要求更小的服务端窗口，或没有兼容参数组合时，连接仍可按未压缩方式升级。

服务端只尝试压缩至少 128 字节的文本或二进制消息，压缩后更短才使用压缩帧。入站解压后的消息仍受 64 KiB 限制。核对方式见[升级和收发测试](../../crates/kxed/src/protocol/ws/deflate/tests.rs)。

## 订阅中断后如何恢复

| 入口 | 重连后的动作 |
| --- | --- |
| `/_rpc/ws` 普通订阅 | 重新认证、重新订阅。需要完整状态时用查询或 `snapshot` 取回当前数据。调用帧带 `ack_open: true` 时，服务端在流开始推送前回一帧 `open`，页面脚本 `$kxed.rpc` 借此对无序号订阅自动重订，见 [RPC-TS](../../crates/plugins/docs/RPC-TS.md#没有序号的流如何恢复) |
| `/_rpc/ws` 可靠主题订阅 | 持久保存最后已处理的 `seq` 和服务端返回的 `epoch`。续订时传 `resume_from` 和 `resume_epoch` |
| `Socket::relay` | 逐个重新订阅并带 `resume: true`。成功回复的 `lagged: true` 提醒客户端重新取状态，断线期间的广播没有回放 |
| 原始 `Ws` | 重新建立业务会话，按自己的协议恢复订阅和进度 |

可靠主题订阅需要 `delivery = "reliable"`、`reliable-push` 特性和 [ReliablePushPlugin](../../crates/plugins/docs/RELIABLE-PUSH.md)。服务端先接入实时流，再读取历史，按序号去重后先交付历史消息。一次最多补发 1024 条。若历史超出保留窗口或收到 `503 topic_lagged`，先重新获取快照，再用新进度订阅。详见[流式过程](../guide/17-procedure-streams.md)和 [TypeScript 传输](../../crates/plugins/docs/RPC-TS.md)。

登录态与业务权限分别复查。内置 RPC 每秒复查凭据，流式查询和订阅每 15 个身份检查周期复查角色、权限和绑定记录的授权。撤销后重新登录或更新权限再订阅，避免用同一份失效凭据反复重连。

## 原始 Ws

通过 `App::ws(path, handler)` 注册 `async fn(Ws) -> Result<(), AppErr>`（仅依赖 `kxed-core` 的插件使用 `WsRoutes::ws`，见 [Plugin 指南第 6 节](../../crates/core/docs/PLUGIN.md#6-注册-websocket-handler)）：

<!-- 不编译：示意原始 Ws 订阅房间并循环解析 JSON 帧，坏帧局部报错不断连 -->
```rust,ignore
async fn chat_ws(mut socket: kxed::net::Ws) -> Result<(), AppErr> {
    socket.join("room:lobby")?;
    while let Some(frame) = socket.recv().await? {
        match frame.json::<ClientMessage>() {
            Ok(msg) => handle_message(&socket, msg).await?,
            Err(err) => socket.send_text(err.code())?,
        }
    }
    Ok(())
}
```

处理函数返回 `Err` 会关闭整条连接，错误只写服务端日志。希望个别格式错误的消息不影响后续消息时，在读取循环内处理该错误。需要自定义二进制分帧或数据报时，另见 [TCP 与 UDP](TCP-UDP.md)。

## relay 通道

光标位置、「正在输入」这类不落库的消息，可以由服务端直接转发给同一主题的其他连接，发送者自己收不到。消息要写库或执行业务校验时，写成 [Procedure](PROCEDURE.md)。

在 `App::socket("/ws", Socket::new().relay::<Typing>("room.{id}"))` 中，`Typing` 是可以反序列化的事件，`room.{id}` 是允许客户端发送的主题模式，用 `.` 分段。同一事件可以登记多个模式。模式写错时，`App::socket` 让应用启动失败并给出原因。直接用 `Socket::into_handler` 转换时，同样的错误会触发 panic。

- 客户端先订阅主题才能往里发。主题不匹配、尚未订阅、`body` 解析失败或超过 4 KiB 时，这一帧被拒绝，错误码见 [SPEC 订阅帧](SPEC.md#订阅帧)。
- 每条连接每秒最多发 10 帧，校验失败的帧也计数。同一个 `Socket` 下，每个主题每秒最多转发 50 帧。超出时返回 429 `rate_limited`，连接不断开。
- 主题模式只限制往哪里发。订阅时只检查主题名和数量，不检查用户能否查看这个房间。私有业务数据改用有授权检查的订阅，或自己写 [`Ws` 处理函数](#原始-ws)。

> [!WARNING]
> `Socket::relay` 原样透传客户端发来的 `body`，不附加服务端可信发送者标识。接收端不要相信载荷里自称的用户身份，任何发送者都能伪造它。

### 帧与应答

以下假设 `Typing::NAME` 为 `"typing"`，每个代码块是一条 JSON 消息。两个客户端先订阅同一个主题，再由其中一端发事件。另一端应收到事件，发送端只收到对应的 `reply`。

```json
{"type":"subscribe","topic":"room.7","ref":"1"}
```

```json
{"kind":"typing","topic":"room.7","body":{"active":true},"ref":"2"}
```

```json
{"type":"unsubscribe","topic":"room.7","ref":"3"}
```

`kind` 最长 256 字节，`ref` 最长 32 字节。每条连接最多订阅 256 个主题，超出时返回 `429 topic_limit_exceeded`，先退订不再使用的主题再重试。空主题和含控制字符的主题会被拒绝。

订阅和退订都会返回 `reply`。事件带合法 `ref` 时按 `ref` 应答，不带时成功不回复，失败返回 `type: "error"`。检查 `ok`、`status` 和 `error`，把失败对应到原请求。收到应答只表示服务端处理了这一帧。

连接断开后订阅会被清除。重连时逐个发送 `{"type":"subscribe","topic":"room.7","ref":"4","resume":true}`，成功回复包含 `"lagged":true`。服务端不回放断线期间的透传事件，客户端应重新获取当前状态。已登录的连接空闲时也会复查凭据，凭据撤销或过期后需要重新认证，见[订阅中断后如何恢复](#订阅中断后如何恢复)。

## 推送与广播

在任意上下文（HTTP、Procedure、Task、Resident 或 Ws）中均可调用 `ctx.push(uid, event)` 与 `ctx.broadcast(topic, event)` 跨进程向客户端推消息：

| 对比维度 | `ctx.push(uid, event)`（按用户单播） | `ctx.broadcast(topic, event)`（按主题广播） |
| --- | --- | --- |
| 目标定位 | 查全集群 Presence 表定位 `socket.bind(uid)` 的连接 | 本机扇出 + 向每个存活远程进程各发一帧（可用 `.except(ws.connection_id())` 排除本机发送者） |
| 返回类型 | `Result<bool, PushError>`。`Ok(true)` 表示队列接纳，已知远端路由时不等对端确认。`Ok(false)` 表示当前不在线 | `Result<(), BroadcastError>`。本机或任一远端发送队列接纳即返 `Ok(())`，不等远端确认 |
| 拒绝与未知错误 | `Rejected` 确定未送达。`InvalidGuard` 返 500 `push_invalid_guard`，自定 uid 冒号前须为合规小写 guard 名。`Unconfirmed` 可能已送达，不可盲目重发 | 目标全部拒收时返回 `Rejected`。单机空房间也可返回成功，查在线请用 `topic_members` 或 `is_online` |
| 重试与副作用边界 | 数据库写入后调 `push` 遇到过载须接 `.after_side_effect()?`（见 [HTTP 返回错误](HTTP.md#返回错误)） | 不要用 `CallRetry` 重试整次广播，否则已收到的连接会重复收到消息 |

需要客户端必达确认时请结合回执或持久 `Task`；单元测试无需建真实连接，直接用 `TestApp` 的 `assert_pushed::<E>` 与 `assert_broadcast::<E>` 断言（见[集成测试](TESTING.md#eventbroadcast-与-push-断言)）。

## 服务端订阅 topic

后台协程需要将某个房间或频道的广播同步到搜索索引或外部流时，调用 `ctx.subscribe_topic("rooms.7")?` 获取服务端消息流：

- **流式解码**：返回的 `TopicSubscription` 实现 `Stream<Item = Result<TopicMessage, AppErr>>`，可直接链式调用 `.into_events::<E>()` 按事件类型过滤解码（不做权限校验，全集群发往该 topic 的广播均会到达）。
- **有界缓冲与落后重订**：单订阅固定缓冲 64 条（占本进程连接表槽位，不占外部 `server.connections.max`）；消费过慢时丢弃新消息并计入 `kxed_topic_subscription_drop_total`，消费完积压帧后返回 `503 topic_lagged` 结束流，调用循环据此重新订阅即可。不允许丢消息的业务请改用 `ctx.emit` + `#[on(E, durable)]`。

## presence 成员表

本机订阅连接、已登记成员和实时查询到的用户是三种不同的计数。只调 `join(topic)` 的连接可以收到广播，只有调用 `join_with(topic, &meta)` 的连接会在[成员跟踪](../../crates/runtime/docs/PRESENCE-GUIDE.md#成员跟踪)中登记元数据。

| 方法 | 网络开销 | 返回内容与适用场景 |
| --- | --- | --- |
| `ctx.has_topic_subscribers_local(topic)` | O(1) 零跨进程请求 | 判断本进程是否有至少 1 条连接或 `TopicSubscription` 订阅了该 `topic`（等价于 `topic_connection_count_local(topic) > 0`），适合本机事件短路 |
| `ctx.topic_connection_count_local(topic)` | 读取本机订阅表 | 同一用户开两个连接加入时计 2，服务端订阅也占一个位置 |
| `ctx.has_topic_presence(topic)?` | O(1) 读取本机同步副本 | 是否有已登记成员。返回 `false` 时仍可能有只订阅广播的连接 |
| `ctx.topic_presence_count(topic)?` | O(1) 零跨进程请求（直读本机同步副本） | 返回全集群 `topic_presence` 副本中该 `topic` 的在线去重成员数，适合房间/大屏在线人数展示，避免克隆整份成员列表 |
| `ctx.topic_presence(topic, limit)?` | 读取本机同步副本 | 返回 `Ws::join_with` 登记的成员及其 JSON 元数据，超出条数时 `truncated` 为真 |
| `ctx.topic_members(topic, limit).await?` | 并发询问各存活实例，期限 2 秒 | 取订阅连接绑定的 `uids`，不要求登记元数据。检查 `is_complete()`，结果可能截断或有节点未答 |

多实例部署下，每条 WebSocket 连接始终锚定在接入它的边缘实例（`ref` 应答在本地完成，不走 Fabric）；棋牌对局、协作文档等权威房间状态请放入 [Resident](../guide/14-residents.md)，通过 `ctx.resident::<Room>(id).call(..)` 串行读写。

## Ws 的方法

`Ws` 上下文可以调用 `state`、`submit`、`emit`、`resident`、`push` 和 `broadcast`。跨能力调用见 [SPEC](SPEC.md#121-跨能力调用一览)。管理当前连接时使用下列方法。

| `Ws` 方法 | 用途与边界说明 |
| --- | --- |
| `recv().await` | 读取下一帧：`Ok(None)` 表示对端关闭或探活超时；单帧超 64 KiB 以 `1009` 关闭连接；Ping/Pong 由底层自动处理，`WsFrame::json::<T>()` 解码失败返 400 |
| `send_text(..)` / `send_bytes(..)` / `send(event)` | 向当前连接非阻塞写入，发送队列满立即返回 `Reject::Busy`；需短暂等待队列腾空可用 `send_text_wait(..).await`（最多等 1 秒） |
| `bind(uid)` / `unbind()` | 将当前连接绑定到 Presence 路由表（已登录用户传 `identity.uid()`），绑定后方可被 `ctx.push(uid, ..)` 寻址 |
| `join(topic)` / `join_with(topic, &meta)` / `leave(topic)` | 加入或退出本机 `broadcast` 主题；`join_with` 同时以已绑定的 `uid` 写入全集群 Presence 成员表 |
| `filter_outbound(\|topic, frame\| ..)?` | 出站广播写入该连接前按接收者脱敏改写或返回 `None` 丢弃（同步回调，panic 按丢弃处理） |
| `identity()` / `require_identity().await?` | `identity()` 为握手快照；`require_identity()` 默认每次核查认证存储，高频消息循环前可调 `revalidate_every(interval)` 设定复查周期（见 [认证撤销合同](../../crates/plugins/docs/AUTH.md#撤销与活动)） |
| `connection_id()` / `client_ip()` / `close()` | 获取供 `.except(..)` 排除自身的连接 ID、握手客户端 IP 以及主动请求关闭连接 |

## 断开用户

权限变更、封号或会话吊销时，按范围选择断连方式：

- **主动踢出全集群连接**：调用 `ctx.disconnect_user(uid, reason)?`，按原因区分关闭码与客户端行为：`CloseReason::Unauthorized`（`4001` / `unauthorized`，令牌失效或登出）、`CloseReason::Replaced`（`4002` / `session_replaced`，顶号抢占，`presence.single_connection = true` 自动使用此原因踢掉旧连接）、`CloseReason::PolicyViolation`（`1008` / `policy_violation`，违规封禁）。返回本进程关闭条数，若有远端节点繁忙未收下通知则返回 `Rejected(Busy)`，原样重试幂等。
- **吊销全部凭据联动断连**：在认证插件上执行 `revoke(subject, RevokeScope::All)` 会自动断开对应 `Uid::of(guard, subject)` 的连接，不影响其他 guard。
- **单设备或单会话吊销**：依托连接复查机制生效，内置 `/_rpc/ws` 每秒自动复查，原始 `Ws` 在下次 `require_*` 复查未通过时断开。

## 连接存活

| 协议 | 超时触发条件 | 断开行为与监控指标 |
| --- | --- | --- |
| WebSocket | 连续 `server.websocket.read_idle_timeout`（默认 60 秒）无任何入站帧（含 Pong） | 服务端每 `min(15s, read_idle_timeout / 4)` 自动发 Ping；超时关闭连接并累加 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| 业务 TCP | 首帧超 `server.tcp.first_frame_timeout`（默认 10 秒）或后续空闲超 `server.tcp.read_idle_timeout`（默认 5 分钟） | 关闭连接，`Tcp::recv` 返回 `None`，累加 `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"\|"read_idle"}` |

对端网络静默黑洞时，只推不读的 WebSocket 由出站写协程在约 30 秒内探测断开，所有套接字连续 60 秒写阻塞均强制关闭；业务 TCP 的 `Tcp::recv` 读到 `FIN` 即结束连接，因此「发完请求等响应」的客户端不可提前调用 `shutdown(Write)` 半关闭写端（详见 [SPEC 第 5.2 节](SPEC.md#52-websocket)）。
