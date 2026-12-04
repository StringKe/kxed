# WebSocket 参考

本文是原生 WebSocket（`App::ws`）、轻量直转通道（`Socket::relay`）、跨实例单播与广播（`push` / `broadcast`）、Presence 在线成员表与连接探活的速查手册。常规实时业务调用与服务端事件流优先写成 [Procedure](PROCEDURE.md)（自带 `/_rpc/ws` 多路复用与自动身份复查，见 [SPEC 第 4.2 节](SPEC.md#42-对外传输-_rpc)）；需要自定义帧格式、客户端瞬态直转或操控底层连接时查阅本文（入门见 [WebSocket 教程](guide/24-websocket.md)）。

```mermaid
flowchart TD
    q1{"需要自定义文本或二进制帧协议?"}
    q1 -- "是" --> raw["App::ws 原始 Ws<br/>自管 recv 循环与编解码"]
    q1 -- "否" --> q2{"只是无需落库与鉴权的瞬态状态?"}
    q2 -- "是（如正在输入、光标位置）" --> relay["App::socket + Socket::relay<br/>服务端直接转发给同 topic 成员"]
    q2 -- "否（常规业务读写与事件订阅）" --> proc["#[query] · #[mutation] · #[subscription]<br/>走内置 /_rpc/ws 强类型传输"]
```

## 原始 Ws

通过 `App::ws(path, handler)` 注册 `async fn(Ws) -> Result<(), AppErr>`（仅依赖 `kxed-core` 的插件使用 `WsRoutes::ws`，见 [Plugin 指南第 6 节](../crates/core/docs/PLUGIN.md#6-注册-websocket-handler)）：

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

- **单帧容错与断连边界**：handler 返回 `Err` 会立即关闭整条连接（错误仅写服务端日志）；若单条格式错误的客户端消息不应断开连接，请在循环内 `match` 处理错误而非用 `?` 抛出。
- **原生 TCP / UDP 监听**：`App::tcp("game", TcpService::new(h))` 与 `App::udp("game", UdpService::new(h))` 分别处理 `kxed::net::{Tcp, Udp}`，它们不经过 HTTP 认证管线，由业务协议自行鉴别对端身份（见 [SPEC 第 6 节](SPEC.md#6-业务-tcp-和业务-udp)）。

## relay 通道

「正在输入」或白板光标这类无需落库的瞬态事件，用 `App::socket(path, Socket::new().relay::<Typing>("room.{id}"))` 交由服务端在同 topic 连接间直接转发：

- **配额与格式限制**：topic 模板以 `.` 分段（不匹配返 `403 relay_not_allowed`），发送方必须已订阅该 topic，单包 `body` 上限 4 KiB（超限返 413，超频返 429，见 [SPEC 订阅帧](SPEC.md#订阅帧)）。
- **协议帧结构**：订阅与退订发送 `{"type":"subscribe","topic":"room.7","ref":"1"}` / `{"type":"unsubscribe","topic":"room.7"}`（带 `ref` 必收一次 `reply`）；上行直转帧为 `{"kind":"<事件名>","body":{..},"topic":"room.7"}`。

> [!WARNING]
> `Socket::relay` 原样透传客户端发来的 `body`，不附加服务端可信发送者标识，客户端绝不可采信载荷内自称的用户身份；需要可信身份或持久化的业务动作请写成 [Procedure](PROCEDURE.md)。

## 推送与广播

在任意上下文（HTTP、Procedure、Task、Resident 或 Ws）中均可调用 `ctx.push(uid, event)` 与 `ctx.broadcast(topic, event)` 跨进程向客户端推消息：

| 对比维度 | `ctx.push(uid, event)`（按用户单播） | `ctx.broadcast(topic, event)`（按主题广播） |
| --- | --- | --- |
| 目标定位 | 查全集群 Presence 表定位 `socket.bind(uid)` 的连接 | 本机扇出 + 向每个存活远程进程各发一帧（可用 `.except(ws.connection_id())` 排除本机发送者） |
| 返回类型 | `Result<bool, PushError>`：`Ok(true)` 已入目标节点队列，`Ok(false)` 当前不在线（非错误） | `Result<(), BroadcastError>`：本机或任一远端接纳即返 `Ok(())`，不等远端确认 |
| 拒绝与未知错误 | `Rejected` 确定未送达（`InvalidGuard` 返 500 `push_invalid_guard`，自定 uid 冒号前须为合规小写 guard 名）；`Unconfirmed` 可能已送达，不可盲目重发 | 仅当本机无订阅者且远端全部拒收时返 `Rejected`（空房间远端满载也会触发，查在线请用 `topic_members` 或 `is_online`） |
| 重试与副作用边界 | 数据库写入后调 `push` 遇到过载须接 `.after_side_effect()?`（见 [HTTP 返回错误](HTTP.md#返回错误)） | 切勿套用 `CallRetry` 重试整次广播，否则已收到的连接会重复收到消息 |

需要客户端必达确认时请结合回执或持久 `Task`；单元测试无需建真实连接，直接用 `TestApp` 的 `assert_pushed::<E>` 与 `assert_broadcast::<E>` 断言（见 [testing 说明](../crates/kxed/src/testing/README.md#eventbroadcast-与-push-断言)）。

## 服务端订阅 topic

后台协程需要将某个房间或频道的广播同步到搜索索引或外部流时，调用 `ctx.subscribe_topic("rooms.7")?` 获取服务端消息流：

- **流式解码**：返回的 `TopicSubscription` 实现 `Stream<Item = Result<TopicMessage, AppErr>>`，可直接链式调用 `.into_events::<E>()` 按事件类型过滤解码（不做权限校验，全集群发往该 topic 的广播均会到达）。
- **有界缓冲与落后重订**：单订阅固定缓冲 64 条（占本进程连接表槽位，不占外部 `server.connections.max`）；消费过慢时丢弃新消息并计入 `kxed_topic_subscription_drop_total`，消费完积压帧后返回 `503 topic_lagged` 结束流，调用循环据此重新订阅即可。不允许丢消息的业务请改用 `ctx.emit` + `#[on(E, durable)]`。

## presence 成员表

按是否需要跨节点实时确认，选择以下两种在线成员查询方式（节点崩溃后的成员清理收敛窗口见 [Presence 成员跟踪](../crates/runtime/docs/PRESENCE-GUIDE.md#成员跟踪)）：

| 方法 | 网络开销 | 返回内容与适用场景 |
| --- | --- | --- |
| `ctx.has_topic_subscribers_local(topic)` | O(1) 零跨进程请求 | 判断本进程是否有至少 1 条连接或 `TopicSubscription` 订阅了该 `topic`（等价于 `topic_connection_count_local(topic) > 0`），适合本机事件短路 |
| `ctx.has_topic_presence(topic)?` | O(1) 零跨进程请求（直读本机同步副本） | 判断全集群 `topic_presence` 副本中是否有已登记观众，适合多实例下「有人看才查库发广播」短路优化 |
| `ctx.topic_presence_count(topic)?` | O(1) 零跨进程请求（直读本机同步副本） | 返回全集群 `topic_presence` 副本中该 `topic` 的在线去重成员数，适合房间/大屏在线人数展示，避免克隆整份成员列表 |
| `ctx.topic_presence(topic, limit)?` | 零跨进程请求（直读本机同步副本） | 返回成员列表及 `App::presence_info` 登记的扩展元数据（未登记为 `null`），适合高频读取房间在线名单 |
| `ctx.topic_members(topic, limit).await?` | 实时并发询问各存活实例（2 秒期限） | 返回在线 `uids` 与超时未答节点数 `unreachable`，适合需要当场核实存活状态的逻辑 |

多实例部署下，每条 WebSocket 连接始终锚定在接入它的边缘实例（`ref` 应答在本地完成，不走 Fabric）；棋牌对局、协作文档等权威房间状态请放入 [Resident](guide/14-residents.md)，通过 `ctx.resident::<Room>(id).call(..)` 串行读写。

## Ws 的方法

未设 `server.websocket.bind` 时 WebSocket 复用 HTTP 端口升级；配置后则绑定到独立监听端口。`Ws` 上下文除支持 `state`、`submit`、`emit`、`resident`、`push`、`broadcast` 外（见 [SPEC 跨能力调用](SPEC.md#121-跨能力调用一览)），提供以下连接管理方法：

| `Ws` 方法 | 用途与边界说明 |
| --- | --- |
| `recv().await` | 读取下一帧：`Ok(None)` 表示对端关闭或探活超时；单帧超 64 KiB 以 `1009` 关闭连接；Ping/Pong 由底层自动处理，`WsFrame::json::<T>()` 解码失败返 400 |
| `send_text(..)` / `send_bytes(..)` / `send(event)` | 向当前连接非阻塞写入，发送队列满立即返回 `Reject::Busy`；需短暂等待队列腾空可用 `send_text_wait(..).await`（最多等 1 秒） |
| `bind(uid)` / `unbind()` | 将当前连接绑定到 Presence 路由表（已登录用户传 `identity.uid()`），绑定后方可被 `ctx.push(uid, ..)` 寻址 |
| `join(topic)` / `join_with(topic, &meta)` / `leave(topic)` | 加入或退出本机 `broadcast` 主题；`join_with` 同时以已绑定的 `uid` 写入全集群 Presence 成员表 |
| `filter_outbound(\|topic, frame\| ..)?` | 出站广播写入该连接前按接收者脱敏改写或返回 `None` 丢弃（同步回调，panic 按丢弃处理） |
| `identity()` / `require_identity().await?` / `require_role(r).await?` | `identity()` 为握手快照；`require_*` 默认每次核查认证存储，高频消息循环前可调 `revalidate_every(interval)` 设定复查周期（见 [认证撤销合同](../crates/plugins/docs/AUTH.md#撤销与活动)） |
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
